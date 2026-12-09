# Tandem v3 build record

[Back to the README](../README.md)

This tracks what's built from the [PRD/TRD v3](../Tandem_PRD_TRD.md), the [integrity addendum](../Tandem_Autonomous_Integrity_Addendum.md) and the final technology stack (Rust core, Axum server, SvelteKit dashboard that keeps the current look, PostgreSQL, SQLite). The decisions made on 30 November 2026:

- Remove Tandem's own submissions, reviewers and credit approval. Programs read hours through an API.
- Proposed canonical policy: evaluated delegated execution with diminishing credit (`delegated-v2`, PRD 3.1 section 9.7). It runs in shadow until ZRL approves it, and `strict-v1` is published until then.
- Follow the Rust stack. Use Svelte only because it can reproduce the current interface exactly.
- Bring the team's `@fsquare/ui` library over to Svelte (Bits UI), restyled to Tandem. The owner confirmed on 30 November 2026 that its BoardUI-based parts may be used; BoardUI's MIT notice stays in [THIRD_PARTY_NOTICES](../THIRD_PARTY_NOTICES.md).

The Python recorder and Go service were removed when `v3` became `main`; they remain in git history before that commit.

## Stages

| Stage | State |
| --- | --- |
| 1. Time engine (`crates/engine`, `crates/events`) | **Built and tested** |
| 2. Server (Axum, SQLx, PostgreSQL job queue, OAuth, SSE, measurements) | **Built and tested.** Gaps below |
| 3. Dashboard (SvelteKit, Bits UI, same look) | **Built and checked in a browser.** Gaps below |
| 4. Recorder daemon and CLI (Rust, `crates/daemon`) | **Built and tested on Linux with simulated input.** Gaps below. It is the recorder the hosted beta pairs with |
| 5. TypeScript SDK, installers, research loop (addendum phases A and B), landing copy, removing the Go and Python code | **SDK built** ([sdk/typescript](../sdk/typescript/README.md), not published). **Installers and release builds written** ([packaging](../packaging/README.md)); only the Linux installer has run, and nothing is released. The rest is not started |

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
| Cases A07, A09-A11, A18, A19, A22-A28, A40, A43; addendum I01, I02, I10, I11, I14 | Pass on synthetic events |
| `delegated-v2`: every row of the proposal's table and the developer A/B example, the 3x cap, the rolling window across tasks and midnight, parallel agents, human overlap, direction and evaluation timing, failed experiments, no-progress runs, repeat loops, strict still crediting no agent time (A67-A73) | 13 tests pass |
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
| Devices | 10-minute pairing codes, device keys that can only send events, create or list projects and link a repository once (`PUT /api/v1/projects/{id}/repo`), revocation |
| Intake | Batches of up to 200 envelope v1 events, per-event accepted, duplicate, conflict or rejected. Rejects unknown fields, other devices' IDs, other members' projects, future times and anything older than 30 days |
| Computing | A PostgreSQL queue with a 3 s debounce, `SKIP LOCKED` and a per-member lock. A new revision only when the result changes. Revisions that measurements pin are kept. The database itself rejects overlapping credit |
| Hours | Project and total time, daily totals, evidence with reason codes, and analytics with agent runtime. The `delegated-v2` figure appears only to the signed-in owner, never to apps |
| Measurements | Pinned figures with idempotency keys, revision checks, supersession and 90-day expiry. Evidence comes from the pinned revision |
| Programs | OAuth authorization code with PKCE S256, exact redirects, 30-minute access tokens, rotating refresh tokens, revocation on code or refresh reuse, per-project grants, access log |
| WakaTime | Editors with a WakaTime plugin work by pointing `api_url` at `/api/compat/wakatime/v1` with a UUID key (the shape the plugins require). Paths, branches, lines and cursors are dropped before storing; "AI coding" heartbeats are skipped; resent queues add nothing; the status bar shows Tandem's published figure. Reads use the same key: `users/current`, `summaries`, `projects`, `stats/projects`, `durations?date` (the credited stretches of one UTC day), `heartbeats?date` (the same day's list, without the file and line a real heartbeat would name, since Tandem stores neither) and `all_time_since_today` return the published ledger by UTC day, and a day range runs from `from` through `to` inclusive |
| Limits | In memory, per instance: 1,000 requests a second in all; 20 sign-in or pairing tries per address, then one every 3 s; 20 a second per address and 2 a second per credential, with bursts, and `Retry-After`. Behind a proxy, set `TANDEM_CLIENT_ADDRESS=forwarded` |
| Retention | Raw events live at most 34 days (the 30-day backfill plus the lookback delegation windows need). Their credit is frozen and carried into every later revision unchanged; pinned figures and totals don't move. Expired codes, tokens, measurements and 90-day-old access logs are removed. Hourly, or `tandem-server retention` |
| Webhooks | `project.time.updated` (only projects in the grant), `project.mapping.updated`, `measurement.superseded`, `grant.revoked` and `ping`. HMAC-SHA256 over timestamp and body, retries for about a day, then a dead letter that can be resent. https only, public addresses only, checked again at send time with the connection pinned, no redirects |
| Deletion journal | `TANDEM_DELETION_JOURNAL`: each deletion is written outside the database before it commits and replayed on start, so an older backup can't bring accounts back. A missing, foreign or older database is refused |
| Problem loops | Brought over from the recorder dashboard (`crates/engine/src/loops.rs`). Worked out from raw events when asked, for the signed-in owner only. They add no time and change no stored figure |
| Hack Club sign-in | Optional (see [setup](#hack-club-sign-in-operator-setup)). OpenID Connect with the authorization code flow, the ID token fully checked, the sign-in bound to the browser that started it, linking for signed-in members, disconnect, random pseudonymous handles that members can change |
| Other | Live `revision.changed` events across processes (PostgreSQL notify), public profile (handle only unless shared), export, account deletion, an owner-only week overview, the built dashboard served beside the API, OpenAPI 3.1 from the route list |

The API suite (`crates/server/tests/api.rs`, 18 tests) runs against PostgreSQL 17 (A43, A46, A50-A53, A57, A60, A74, cross-account checks, WakaTime, retention, webhooks to a real receiver, problem loops, static serving, a batch over the 200-event limit, and a retry loop stopped by the limiter), plus unit tests for the limiter, address checks and retention boundary. `crates/server/tests/evidence_requests.rs` (11 tests) and `crates/server/tests/compat.rs` (4 tests) cover the evidence requests and the WakaTime reads, including that their totals equal `GET /api/v1/time` for the same range. The full `cargo test -p tandem-server` run (178 tests, including replay, measurement history and the credit chunks) also passes against PostgreSQL 17 on the current tree. In a smoke test with the built server and a separate worker, an uploaded event reached the live stream in 3.5 s.

**Not built yet in stage 2:**
- Load tests.
- A browser suite that drives the client against a running server. There is no `apps/e2e`; the only Playwright test is `apps/dashboard/tests/browser/smoke.pw.ts`, which renders the static build with no API behind it. The offline, clock-skew, rejection, limit and resend cases live in the server suites instead (`tests/api.rs`, `tests/replay.rs`).

### Added after the first stage 2 pass

- **Personal breakdown** (`GET /api/v1/breakdown?from&to`, signed-in member only). Counted time by editor, language and operating system, and agent runtime by harness, model and operating system. Counted parts add up to `GET /api/v1/time` for the same range, and agent runtime is never added to it. Editor and language come from editor heartbeats (the recorder's WakaTime endpoint and the WakaTime route). The operating system is the platform the computer reported when paired (`linux` from `linux-x86_64`). Editor keys report none, and the WakaTime user agent's OS isn't read. The heartbeat `os` field exists in the event format, but nothing sends it.
  - A counted moment takes the value its project's last editor heartbeat reported inside the same credited span. Before the first such heartbeat, or after one with no value for that dimension, it is `not_reported`. Two devices that disagree at one instant cancel out: that moment is `not_reported`.
  - Moments before the raw-event boundary (the ledger's `frozen_before_ms`) are `detail_expired`. Their credit stays, their detail doesn't, and nothing is guessed. Agent runs survive retention because they're kept in the ledger.
  - An agent moment goes to the run that started first, ties by device and run ID, so overlapping runs count once, as project analytics count them. Editor and language aren't sent for agent runs, so they aren't broken down.
- **Access log** (`GET /api/v1/access-log`, newest first, `before` cursor). Each app read is logged with the app's name, which stays after the grant is revoked or the app is deleted (`access_log.app_name`, migration 0005). Reads that weren't logged before are now: `GET /me`, `GET /projects/{id}`, `GET /days`, `GET /projects/{id}/days`, `GET /measurements/{id}`, and a repeated pin with the same key. Entries hold the kind of read, the project and the app, never content. Kept 90 days.
- **Source health** (`GET /api/v1/integrations`). Per device and source: when the server last received something, and the recorder's `source.health` reports (screen lock state, dropped data, newest 10 kept). A source with no coverage report has status `unknown`, never `ok`. The recorder is judged by its screen lock report.
- **Sign in again before a sensitive action.** When Hack Club sign-in is enabled and linked, account deletion, export and Hack Club disconnection require a session less than 10 minutes old. Older sessions receive 403 `recent_sign_in_required`. Migration 0005 backdates existing sessions by their 30-day lifetime. The confirmation route (`/api/v1/auth/hackclub/start?reauth=true`) sends `prompt=login` and issues a new session after the linked identity confirms. Members who use invite codes alone can export and delete with their current session.
- **Auditor evidence requests** (`evidence_requests`, migration 0010). A program asks the owner of one of its own pins for the evidence behind that figure: `POST /api/v1/measurements/{id}/evidence-requests` (OAuth `evidence:read`) with a `request_key` of yours, a `purpose` (`verification`, `dispute`, `audit`) and the `extra` kinds (`intervals`, `devices`, `findings`) you want beyond the summary. `GET /api/v1/evidence-requests/{id}` reads it back. The key is unique per grant and pin, and a repeat after a lost response returns the request made first rather than opening a new one. Nothing wider than the pin's own project and range can be asked for, and another program's or another member's request is a 404.
  - The summary and the sample are released without approval; the `extra` kinds wait for the owner. The seed for the sample is drawn by the server from a pin that already existed, and its SHA-256 commitment is published at request time, so you can check the sample was drawn before the answer. `status` is `ready`, `awaiting_owner`, `denied` or `expired`.
  - An approval covers the kinds listed and runs out, at 7 days by default and 1 to 30 if the owner says otherwise. A pin that expires, or a grant that is revoked, ends the request at once, and a pin may have 20 requests waiting at most. Every read here is logged like other app reads.
  - The owner's side is session-only: `GET /api/v1/evidence-requests` and `POST /api/v1/evidence-requests/{id}/decision`. The dashboard Settings section lists incoming requests with the app's name, project, range, purpose and what each kind would reveal, and answers them; there is no SDK method for either route. `crates/server/tests/evidence_requests.rs` covers the keys, the commitments and the sample, who may read what, the decisions, expiry, revocation and limits, and the ledger agreement.
- **Dashboard.** Settings has Source health, an Access log (paged), the sign-in-again notice, and the Evidence requests section. My week has a collapsed Breakdown below the projects, which loads only when opened.
- **Without a worker.** The web service uses `serve --no-worker`. Reads of current hours process pending uploads, and new recorder events and WakaTime heartbeats notify open dashboards to refresh. A scheduled worker handles queued ledgers and webhooks in the background.
- **Per-day credit chunks** (`credit_chunks`, `credit_chunk_spans`, migration 0011). A new revision used to copy the member's whole history: a year of credited time was rewritten for one minute of new work. Credit is now stored once per UTC day a span starts on, each version tagged with the revision that opened it and the revision that changed it, so a new revision writes rows only for the days that differ. `credit_spans` is a view that resolves the chunks one revision sees, with the same columns and the same rows, so reads, totals, the `frozen_before_ms` carry-forward, pins and revision history are unchanged. A chunk holds whole spans rather than pieces cut at midnight, since cutting them would change what a pinned revision reads back; per-day figures are still clipped to midnights when computed. The per-revision overlap rule became a per-chunk one, and `publish` refuses a revision whose spans overlap across days. Migration 0011 only adds: it groups existing rows into chunk versions, hashing a day the same way the server does so a carried-over day reads as unchanged. `crates/server/tests/chunks.rs` covers the migration, the row counts, a pinned revision and frozen days.

Integration tests cover the access log, breakdowns, source health, recent sign-in and refresh without a worker. Shared helpers are in `crates/server/tests/common/`.

Hack Club documents `prompt=login`. The live sign-in flow, the new pages at 360 px and the breakdown's performance on a long history still need checks.

### Lines and tokens

After comparing Hindsight, Hackatime and WakaTime, the recorder now reports two things their metadata has and Tandem's didn't: lines an agent's edit added and removed (`artifact.change`), and the model tokens a run read and wrote (`agent.run.end`). Claude Code only. Tokens are summed on the computer from the transcript written during the run, cache reads left out; subagent transcripts in separate files aren't read, so those runs are undercounted. `GET /api/v1/breakdown` sums them under `produced`, and an unreported figure is null. Nothing here earns time. Not run against a live Claude Code session; the patch and transcript shapes come from fixtures.

Seen in the other tools and not built: lines typed by hand (needs the editor extension to report diff sizes), commit and pull request overlays, goals with reminders, and a check-in when an agent is busy and you are quiet.

## Stage 3: what exists

`apps/dashboard`: SvelteKit 3 (static single-page build), Bits UI, Kubai line icons, the Allo typeface, TanStack Query and Tailwind utilities, with the stylesheet carried over from the recorder's dashboard so it looks the same. Its API types are generated from the server's OpenAPI document (`pnpm api`). The server serves the build with a strict, hash-based content security policy.

- **My week:** the four figures, the dot chart (your time, with your agent, agent alone), the project grid, what reported, where time went, and setup links.
- **Project:** total, per-day bars, why it counts and what limits it, agent runtime, the owner-only `delegated-v2` figure, saving a fixed figure, rename, repository link, public and archive switches.
- **Settings:** public profile, handle, Hack Club connection, WakaTime keys with the exact config file, devices, app access, evidence requests from your pins, export, account deletion.
- **Problems you worked through:** on My week, with the recorder dashboard's card. Picking a day narrows it.
- **Developers:** OAuth apps and webhooks with delivery history, ping and resend. Plus sign-in (invite code or Hack Club), app consent and the public profile.
- **API reference (`/docs`):** reads `/api/v1/openapi.json` in the browser, so it can only describe routes this server has. Grouped by tag, searchable by path, description or credential, with parameters, response types and the fields of each schema. Descriptions are rendered as text and ticked words as code, never as HTML, so the page needs no CSP exception. Anyone can open it without signing in.

Checks: `pnpm check` (no errors or warnings), `pnpm test` (dot chart, formatting, week boundaries, and `src/lib/docs.test.ts`, which renders the checked-in OpenAPI document and holds the page to no `{@html}`, no `innerHTML`, and a build policy with no script or connect exception), and a Chromium run against the real server with seeded activity at 1440 and 390 px: no console errors beyond the expected signed-out 401s, no CSP violations, no horizontal scrolling. `crates/server/tests/api.rs` asks the running server for `/docs` and reads back the `Content-Security-Policy` it sends. The page was also opened in Chromium against a real `tandem-server` serving the built dashboard from one origin, with a throwaway database: it listed every route in the served document, including the durations, lifetime and evidence-request reads, the search narrowed to the matching cards and said so when nothing matched, and nothing overflowed at 1280 px. Phone width for this page wasn't checked. It found and led to fixes for a week page that never finished loading, query parameters published as path parameters in the OpenAPI document, and phone reordering rules leaking onto other pages. ECharts, TanStack Table and Superforms from the stack list weren't needed.

Gaps: no screen reader or keyboard-only audit yet and no browser tests in CI. Problem loops disappear when the detailed events do, after about a month. A narrow pass (one test file) on one computer doesn't clear the same failure seen on another, because each computer hashes check targets with its own key. A pass of the whole suite does.

Added in December 2026: charts ported from the team's `@fsquare/ui` library to Svelte (`src/lib/ui/charts/`). My week has an eight-week heatmap and the Breakdown draws bar lists. The area, column and sparkline charts are ported and tested but not placed on a page yet. Checked in Chromium against a real server with seeded activity at 1440 and 390 px: no console errors and no horizontal scrolling.

## Stage 4: what exists

`crates/daemon`, one binary called `tandem` (see its [README](../crates/daemon/README.md)).

| Area | Built |
| --- | --- |
| Hooks | Agent hooks write straight to a private SQLite journal, with no network call. They always exit successfully and print nothing a harness doesn't ask for |
| Claude Code | Prompts, runs, tool calls with keyed signatures, files the agent changed, permission waits, API failures, reply length, and test, build and lint results |
| Codex | Prompts, runs, interrupts, tool calls with keyed signatures, permission waits and the approval that ends them, files an `apply_patch` touched, checks that ran, reply length. A finished call has no documented verdict, so it records as unknown |
| Cursor | Prompts, runs and how they ended, finished tool calls with the start derived from the reported duration, denied and interrupted calls, edited files, checks with a real exit code. No permission waits: those hooks block your work when a hook replies badly, so Tandem registers none |
| Other sources | The same harnesses, plugins and generic adapter as the Python recorder, for prompts and runs |
| Harness matrix | Which signals each harness and version can and cannot provide, and what was read to find that out: [harness-matrix.md](harness-matrix.md) |
| Editors | A loopback server that speaks the existing VS Code extension's protocol, and a WakaTime endpoint that drops paths and branches. Each has its own local key; other Host headers are refused |
| Setup | Connects the tools found, keeps your JSON keys in order, backs files up, leaves unreadable files alone, and `uninstall` removes only its own entries. `setup --server` also pairs through the browser, in the same command |
| Idle check | One number, time since your last input, from Wayland, GNOME, X11, Windows or macOS. It marks prompts sent while you were away as software, and lets focus and scrolling in VS Code count only when input is proven recent. Held in memory by the daemon; hooks ask it |
| Upload | Pairing through the browser or a typed code (https only, except this computer), batches of 200, retry with backoff and `Retry-After`; a repeated batch adds nothing |
| Browser pairing | `tandem login`: a loopback callback with PKCE, one callback carrying its own state, 10 minutes to answer, and a code that only the matching verifier can exchange. See [below](#browser-pairing-and-tools-that-connect-themselves) |
| Browser host, approvals and screen lock | A native messaging host for previews and documentation, per-browser manifests, approvals and interruptions from Claude Code, and the Linux screen lock. See [below](#browser-activity-approvals-and-the-screen-lock). Not run in a real browser; macOS and Windows lock and Windows browser hosts not built |
| Tools installed later | Asked once at setup, and off with `--yes`. When on, checked at start and about hourly. A tool skipped, left out, disconnected or left alone is never connected by itself. `status` and `doctor` say what was connected, with `disconnect` and `auto-connect` to undo |
| Other | Pause, ignore, sleep detection, 30-day and 200,000-event limits, local totals from the same engine as the server |

Checks:

- The command classifier gives the same answer as the Python one on 1,974 command lines.
- Replays through the real engine: a run counts under `delegated-v2` after you review a file it changed; reviewing an unrelated file counts nothing; three hours at a permission prompt adds no agent runtime; a prompt sent 60 times adds under two minutes of your time.
- Tests run the real binary in a throwaway home: no prompt, command, reply or path is stored; setup then uninstall leaves a Claude Code settings file byte for byte as it was. The same round trip is checked against a Codex `hooks.json` and a Cursor `hooks.json` that already hold someone else's hooks, and against a file with comments in it, which is left alone. Every fixture payload is replayed and the journal searched for its leak canaries, and the hook path is timed against its 50 ms bound.
- Against the real server and PostgreSQL: pairing, upload and hours work, a second sync sends nothing, and no path or prompt text reaches the database.
- Idle check: tests cover the rules and, with a stand-in GNOME service, the path from hook to daemon to idle source. On a Hyprland desktop the Wayland version 2 reading connected and counted up; the reset on returning input hasn't been watched there.
- Release build on a desktop i5-12400F: hooks 3.5 ms at the 95th percentile (target under 50 ms), daemon 9.8 MB resident (target under 50 MB), and no measurable idle CPU over 30 s. Old, low-spec hardware is untested.

**Gaps:**

- The idle check's Windows, macOS and X11 readings have never run. A script with changing prompts that runs while you use the computer still counts as you.
- Not yet run against live Claude Code, VS Code or `wakatime-cli`; never run on Windows or macOS. Installers exist, but there is no signed or published release.
- Tool calls now come from Claude Code, Codex and Cursor, so a run from any of the three can qualify under `delegated-v2` on the same evidence, and the harness's brand changes nothing about the credit (`crates/engine/tests/harness_parity.rs`). What each of the three does and does not report is [docs/harness-matrix.md](harness-matrix.md). The Codex and Cursor halves were verified only by replaying payloads written from their published schemas, never against the live tools. A review is still linked only through VS Code (PRD 8.2 forbids linking by timing alone). Include this when proposing the policy.

## Hack Club sign-in: operator setup

Sign-in with Hack Club is off until the server has both a client ID and a client secret. Once it is on, the sign-in page offers only Hack Club; an operator's code can still be entered at `/login?with=code`. The dashboard is labelled beta.

1. In your Hack Club account settings, turn on developer mode. Then open the developer apps page in Hack Club Auth and create an app.
2. Register `TANDEM_ORIGIN` plus `/api/v1/auth/hackclub/callback` as the redirect URI. For the hosted beta, register `https://app.tandem.fazin.surf/api/v1/auth/hackclub/callback`.
3. Give the server these settings (`deploy/v3/compose.yaml` passes them through, so set them on the host, never in the file):

| Variable | Value |
| --- | --- |
| `TANDEM_HACKCLUB_CLIENT_ID` | The app's client ID |
| `TANDEM_HACKCLUB_CLIENT_SECRET` | The app's client secret. It's never printed, logged or sent to a browser |
| `TANDEM_HACKCLUB_ISSUER` | Optional. Defaults to `https://auth.hackclub.com`. Must be https |
| `TANDEM_SLACK_PROFILES` | Optional. The Cachet server Slack display names are read from. Defaults to `https://cachet.dunkirk.sh`; empty turns it off |

Set both the ID and the secret, or neither. Setting one alone stops the server at start. Restart the server after changing them.

What the server asks for and keeps:

- Tandem requests `openid` for the account ID, `verification_status` for verification and eligibility, and `profile` and `slack_id` for the handle. The Hack Club app must have all four scopes ticked, or Hack Club refuses the sign-in.
- It keeps the subject, the issuer, the verification status and whether the provider says the member is eligible, with the times they were linked and checked. Access, refresh and ID tokens are never stored.
- The endpoints come from `{issuer}/.well-known/openid-configuration`, read once per server process. The ID token must be RS256 and signed by a key from the issuer's keys (fetched again once when a token names a key it doesn't have). Its issuer, audience, expiry, issue time, subject and nonce are all checked. Where there are several audiences, `azp` must be this client.
- Sign-in is refused unless the state, the nonce and the browser's cookie all match, and each state works once for 10 minutes.

Behaviour:

- A first sign-in creates a member whose handle comes from their Slack display name, or their first name. Taken names get a number. When neither can be spelled in a handle, it is random, like `builder-1a2b3c4d`; such a handle is replaced at a later sign-in once a name is available. The member can change it in Settings. The old handle is kept nowhere. Each plain sign-in also refreshes the shown name (`users.display_name`, migration 0009) from Slack, falling back to the name already shown and then the first name, so the dashboard, leaderboard and public profile show "Heidi H." while links keep using the handle.
- A signed-in member connects Hack Club from Settings. Each Hack Club account belongs to one member, and each member has one Hack Club account.
- Disconnecting keeps the account and its hours. Once disconnected, the member needs an invite code to sign in again. Operators issue a code for an existing member with `tandem-server invite --existing HANDLE` after confirming account ownership.
- Deleting the account removes the link. The deletion journal still applies, so restoring an older backup deletes the account and its link again, and a later Hack Club sign-in makes a new member rather than bringing the old one back.
- The sign-in routes share the sign-in rate limit.

Tests: `crates/server/tests/hackclub.rs` runs 26 cases against a mock provider on 127.0.0.1. Its RSA key is generated when the tests run, so no key is committed. They cover each refusal above, open redirects, linking, deletion, export, handles and retention.

## Leaderboard and repository links

- **Repository link:** `PUT /api/v1/projects/{id}/repo` (a device key or the web session) sets a project's link. It returns 200 when the link is set now or is already equal. It returns 409 with a stable code: `repo_differs` (another link is set), `repo_by_owner` (the owner set or cleared the link by hand, or sent `repo_url` in a PATCH) or `repo_public` (the project is public). Other members' projects are 404, apps are 403, and empty, http, credentialed or over-long links are 400. The dashboard sends `repo_url` only when the owner changes it. Public profiles show project names, not links. The public refusal stays because the contract lists it.
- **Leaderboard:** off until a member joins, from Settings or the Leaderboard page (`PUT /api/v1/me/leaderboard`). `GET /api/v1/leaderboard?period=week|month` is for signed-in members only: no apps, device keys or anonymous access. It ranks each joined member's counted time under the published policy (strict-v1), from the current revision of their ledger, never a shadow figure. The week runs from Monday 00:00 UTC to today 00:00 UTC, so it's empty on a Monday. The month is the 30 complete UTC days before today. The top 100 are listed, ties share a rank and are ordered by handle, and the viewer's own place is added even below 100. The response has no projects, daily figures, timestamps, IDs or verification status. Leaving or deleting the account removes the member at once, since nothing is cached.
- **Schema:** `migrations/0003_leaderboard_repo.sql` adds `users.leaderboard` and `projects.repo_managed`. The ranking is one query over the current credit spans. At 2,000 members with 200,000 spans it took about 86 ms in a test run, so no index was added.
- **Tests:** `crates/server/tests/leaderboard.rs`, 12 cases.

The totals come from each member's own computer and can't be fully verified. The page says so, and nothing on it decides a reward.

## Research help with made-up examples

Optional, off for everyone until they agree, and unable to change anyone's counted time.

- **Routes:** `GET /api/v1/research/scenarios` and `GET /api/v1/research/contribution-schema` (public, the same for everyone), `GET`/`PUT /api/v1/me/research-preferences` (session only) and `POST /api/v1/research/contributions` (session only, and only for a member who agreed to the current consent version).
- **Payload:** `scenario_id`, `scenario_version`, `response` (`human`, `delegated`, `both`, `insufficient`, `neither`, `not_sure`) and `schema_version`. Unknown fields are refused. There is no free text. A skipped example sends nothing.
- **Storage:** `research_preferences` (consent version, participating, dismissed, which examples were answered) is tied to the account and cascades on deletion. `research_contributions` has no account, device or clock time, only the day it arrived, and is deleted after 365 days. Marking an example answered and storing the answer are separate statements, so one account cannot answer an example twice and no row holds both.
- **Invitation:** `invite` is true only for a member who has counted time and has never answered either way. The dashboard shows it as one dismissible card on Overview and never during setup, and Settings, Privacy & data, always has the same choice.
- **Reading it:** `tandem-server research-tallies` prints counts per example and answer, leaving out any example with fewer than 10 answers.
- **Not built:** statistics worked out from a member's real activity. There is no route for them and the doc says so ([privacy](../PRIVACY.md#research-help-optional-off-by-default)).
- **Tests:** `crates/server/tests/research.rs` (nothing before agreement, only four fields, no account beside an answer and no recount, a refusal that sticks, small groups hidden) and `apps/dashboard/tests/browser/research.pw.ts` (what is sent, keyboard use, no activity read).

## Browser pairing and tools that connect themselves

- **Server:** `POST /api/v1/devices/browser-codes` (a session, same origin, in the sensitive rate-limit class with registration) makes a one-time code valid for 2 minutes, bound to a 43-character S256 challenge. `POST /api/v1/devices/register` accepts `code_verifier`. A browser code needs the matching verifier, and a wrong or missing one uses the code up. A typed code takes no verifier, and one sent with it is refused without using the code. Migration `0004_pairing.sql` adds the nullable `challenge` column. Device and app tokens can't make codes.
- **Dashboard:** `/pair` needs a sign-in, and the layout sends a signed-out visitor to `/login` and back (Hack Club sign-in included). It checks the request first: port an integer from 1024 to 65535, a 43-character challenge, a bounded state and platform. Nothing is sent until Approve or Deny. The code and the state only ever go to `http://127.0.0.1:{port}/callback`. The device name defaults to the system (never a hostname or user name).
- **Recorder:** `crates/daemon/src/login.rs`. Auto-connect lives in `setup.rs` (`due`, `connect_by_itself`, `disconnect`), and the daemon calls it from `local.rs`. Each tool's setup decision is kept in the journal as `tool.NAME`. Only "no decision" and "absent" may be connected by itself.
- **Tests:** `crates/server/tests/pairing.rs` (8 cases: the right verifier, a wrong verifier burning the code, a missing verifier, a verifier sent for a typed code, reuse, expiry, the rules for who may make codes, challenge format, the rate limit). `crates/daemon/src/login.rs` (6 unit cases against the stand-in: right state, wrong state, wrong Host, missing state, denial, timeout). `crates/daemon/tests/login.rs` (6 cases on the real binary, with a fake opener on PATH that records its argument). `crates/daemon/tests/automatic.rs` (8 cases in throwaway homes: consent off, a new tool connected once, disconnected and skipped tools never added again, pause, the on/off command, uninstall turning it off, and unknown names). `apps/dashboard/src/lib/pair.test.ts` (8 cases for the request checks and the callback addresses).
- **End to end, run by hand:** a real `tandem-server` on 127.0.0.1 and the real `tandem` binary in two throwaway homes. `tandem login` printed the address, the approval was made with the same API calls the page makes, the callback paired the computer, the device key sent a hook's events, and `setup --server` finished from one command, the browser approval handled the same way. A typed code from Settings still paired, once. A session-less request and a cross-site request were refused. The script isn't in the repository.

Not run: a real browser on any desktop. The Windows and macOS openers (`rundll32`, `open`) have never run.

## Browser activity, approvals and the screen lock

Built in `crates/daemon` (see its [README](../crates/daemon/README.md#what-counts-and-what-doesnt) for what counts and what doesn't):

- **Browser host** (`src/native.rs`): `surf.fazin.tandem`, framed JSON on stdio as browsers do it. Chrome's origin and Firefox's manifest-path-and-ID starts are recognised only for the two extension IDs in the contract, before any command parsing. Requests are capped at 4 KiB and refused when they have unknown fields, another version, or a value out of range. Nothing but framed replies reaches stdout. A request carries only a port or a category, a slice length and a tab's input age; no URL, title or host.
- **Attribution** (`src/attribution.rs`): a preview belongs to the folder of the process listening on its port. On Linux it's read from `/proc/net/tcp*`, `/proc/<pid>/fd` and `cwd`, with no external command. On macOS it uses `lsof` with fixed arguments and is not run here. Windows says unsupported. A research tab belongs to the one project with your own editor or typed-prompt activity in the last five minutes. Research is never linked to a task.
- **Manifests** (`src/browser.rs`, `setup`): Chrome, Chromium, Edge, Brave and Firefox, each only where its profile folder exists, naming only our two IDs. Setup backs up what it replaces. Uninstall removes ours. The tool is `browser` for `--only` and `--skip`. Windows writes nothing.
- **Approvals and interruptions** (`src/observe.rs`, `human.intervention`): an approval is recorded only when a prompt you decide (`permission_mode` `default` or `acceptEdits`) was followed by its tool running and the desktop showing input after the prompt. The approval is placed at that last input. An interruption is an aborted tool with input in the last five seconds. Tools allowed by rules or policy, classifier and bypass modes, and rejections record nothing. Store migration 3 adds the pending prompt's time and tool signature to `sessions`.
- **Screen lock** (`src/lock.rs`, `src/local.rs`): on Linux the session's `LockedHint` is read through systemd-logind over the system bus with `zbus`, every two seconds, without caching. Changes are recorded as `presence.change`. A person's activity ends an open lock at its own time, so a missed unlock can't outlast the next activity. A failing read is recorded as `source.health` only after ten minutes, with `gap_ms`. A session that never shows a lock is `lock-unconfirmed` and is never called covered. macOS and Windows aren't built.

### What the engine credits

Checked through the real engine (`tandem_engine::compute`, strict-v1 unless named):

| Record | Credit | Limits |
| --- | --- | --- |
| Preview or docs or AI chat slice | A measured span from the slice's start, up to 15 s, in the direct tier. Reason `HUMAN_PREVIEW`, `RESEARCH_LINKED` or `HUMAN_ACTIVITY` (AI chat, see below) | Counted as your time. No task, so it can't qualify delegated work. The two-sided bridge can also join it to the same project's neighbouring observation across up to 120 s |
| Approval | A point, held 20 s forward, as evaluation with a task | A bare click: see below |
| Interruption | A point, held 20 s forward, with a task | As for approvals |
| Prompt, typed | Unchanged | Unchanged |
| Screen lock | Time from lock to unlock is absent | Unchanged from the engine's rule |

AI chat is credited as `HUMAN_ACTIVITY`, not `RESEARCH_LINKED`, because the engine labels only the research surface as research. The recorder sends the surface the PRD names.

### Extension and host together

The built extension in a throwaway Chromium, talking to the recorder that `tandem setup --only browser` installed, recorded an actively used preview of a test project as that project. It recorded nothing while the desktop was idle, for a server outside any project, or while paused, and kept no address, port or title. The desktop's idle time was stood in.

### Bare clicks (engine 1.3.0)

Building this found that the engine counted the wait before an approval as your time: a prompt, then an approval 100 seconds later, gave 120 seconds under `strict-v1`, 80 of them spent waiting for the agent. PRD 8.1 says bare approvals can't vouch for the time before them, so the engine now treats an approval, rejection or interruption as a bare click:

- It counts only its own 20-second hold. It can't open or close a quiet gap, and it doesn't break a gap between two other observations.
- It doesn't end a reading estimate.
- Under `delegated-v2` it can be the act of evaluating, but its time doesn't count toward the 60-second minimum, so "continue" and two approvals are not an evaluation.

Tests: `a_bare_approval_never_closes_a_quiet_gap_and_never_breaks_one` (engine) and three recorder tests. Each fails with the rule removed.

Still true, and part of the proposal to put to Hack Club:

- Typed prompts, previews and research slices still bridge to the same project's next observation across up to 120 seconds, as the PRD's two-sided gap rule says. That can include waiting.
- A browser preview has no task. It counts as your time, but it can't yet be the check that unlocks delegated time: nothing strong links a browser tab to one task (PRD 8.2).

### Judgment calls

- Preview slices are 15 s at most and must have input within the slice. The desktop must show input within the slice plus two seconds. This is stricter than the presence rule (30 s), because the credit is the slice, not a 20-second hold.
- A research tab needs one project with typing in the last five minutes. More than one, or none, records nothing.
- Research and preview go through `human.activity.span` with measured durations, so their credit starts at the slice's start rather than with a forward hold.
- The approval time is the desktop's last input after the prompt, not the moment of the click. Later typing during a long tool run can move it later, still after the prompt.
- Permission modes other than `default` and `acceptEdits`, and a missing `permission_mode`, record nothing. This follows the hooks reference as far as it could be read.
- The lock is polled every two seconds. A failing lock read is recorded only after ten minutes. Human activity heals an open lock at its own time, and a `status` request the journal can't serve answers `ok:false`, `reason: "unsupported"`, the one reason the contract doesn't list for errors.
- The host's `ms` and `interaction_age_ms` are validated against the contract. Interruptions use a 5 s input window, shorter than the 30 s presence rule, because one keypress is the evidence.

### Checks

| Check | Result |
| --- | --- |
| Framing and validation: oversized, truncated, junk, wrong version, extra fields, bad values, other extension IDs | Unit and binary tests pass |
| Port to folder on Linux, with a real child listener in a throwaway project | Pass. No listener, outside a project, the recorder's own port and two projects (v4 and v6 listeners) each name nothing. Two sockets from one project name it once |
| Research through the engine | Pass. Research with nothing typed records nothing and earns nothing. With typing a minute earlier it credits the slice as research, and it has no task |
| Idle and stale input | Pass. A tab with no input for 60 s, and a desktop idle for 60 s, each record nothing |
| Interventions | Pass. An approval after a prompt the person decided, an allowed tool, a policy or classifier decision, a missing mode, a denial, input before the prompt, and no reading each behave as specified |
| Lock with a fake source | Pass. A lock and its unlock cut credit. A missed unlock ends at the next human activity. Earlier activity doesn't end a lock. A failing read keeps an open lock, and is recorded after ten minutes |
| End to end, release binary, throwaway home, framed stdio | Pass. Status, a preview against a real `python3 -m http.server` in a project, refused and idle requests, research before and after a typed prompt, the recorder's own port, and the journal rows (surface and activity only) |
| `cargo test -p tandem-recorder -p tandem-engine` | See the final run below |
| `cargo build --release -p tandem-recorder` | 12.55 MB. `ldd`: only libc, libm, libgcc and the dynamic loader |

Not run here: macOS and Windows (code, `lsof` parsing and manifests are untested there; the Windows lock is unbuilt); a real browser, with any extension; a Claude Code session through a real permission prompt; a desktop with a real logind session and screen lock; Edge, Brave and Firefox locations on a real machine; Firefox's argument order against a real Firefox.

## Feature records on the device (stream I)

Built, in `crates/daemon`:

- A `features` setting in the journal's own `meta` table, off until it is written, read per report rather than cached,
  so `tandem features off`, `tandem pause` and `tandem ignore` stop the reading on the next hook call (M54).
- `tandem features on|off|status`. `on` prints every field a record can hold, the two extractor ids and their rule
  digests, and what is never in a record, then moves the switch and dates the agreement in the journal; a second `on`
  says it is already on instead of repeating the disclosure. `status` shows the state, since when, the record schema
  version and the extractor digests. `tandem status` shows the switch.
- The Claude Code, Codex and Cursor hook handlers pass the prompt or patch text they already receive to the extractor
  in process. A `feature.record` event is written with the run, task and project ids the hook already had; no
  identifier comes out of the text. The text is dropped before anything is logged, journaled or queued (M27).
- Three diff shapes are read, because three harnesses report an edit differently: Cursor's `edits[].old_string` and
  `new_string`, Claude Code's `tool_response.structuredPatch`, and Codex's `apply_patch` command. All three are turned
  into the unified-diff grammar the extractor parses. Reads are capped at 256 KiB and 20,000 lines, and paths the
  rules guard (key and credential names and suffixes, binaries, anything already excluded) are skipped, not read.
  An unsupported language is a missing flag, never a negative label.
- The wait is a bound, not a hope: a hook gives the extractor 25 ms (`TANDEM_FEATURES_BUDGET_MS` is the test seam),
  then notes `features-late` once per ten minutes and answers the harness as if nothing happened. A worker that
  outlived its hook is joined by the next one in that process, so a late record is dropped rather than freed under.

Verified:

- `nothing_is_read_for_features_until_the_command_says_so`, `turning_it_on_shows_the_whole_of_a_record_and_dates_the_agreement`,
  `turning_it_off_stops_it_and_says_so`, `a_second_yes_does_not_repeat_the_disclosure`,
  `a_hook_never_waits_on_an_extractor_that_is_late`, `text_past_the_cap_is_left_alone`,
  `a_secrets_file_or_a_binary_is_never_read`, `pausing_stops_the_reading_too`, `an_ignored_folder_is_never_read`
  (9 in `crates/daemon/tests/features.rs`, real binary, throwaway home, no daemon, no port).
- `switching_it_on_adds_records_and_writes_no_text` puts a switch-on replay beside the same replay with the switch
  off: every non-record row is the same, the record's payload id equals its envelope id, no uuid or digest field
  holds anyone's text, and the canary words are absent from the journal file itself.
- `a_record_leaves_the_machine_and_its_words_do_not` (M28, M29) reads outbox rows, every byte of the state folder and
  every body posted to a local capture server, against a report carrying a live-format key, a token, an address, a
  name, a path, a session id, a ticket and a passphrase. Text is searched for runs of four characters, the whole
  folder for six, since a short run of letters can be page bytes that only look like words. What was posted also
  survives `Event::parse` and holds only ids, digests and closed labels.
- `a_record_is_the_closed_shape_or_nothing` (M30) feeds 21 hostile records through the strict decode in
  `crates/events` and rejects each: an unknown field, a sentence where a label belongs, a path in a tag list, an
  id that is not one, a confidence that is not a level, a count past the cap, an eighteenth capability, a repeated
  label, a label claimed and called missing, a record about another event or another project, a version it does not
  know, a time past the ceiling.
- `a_hook_answers_within_its_bound_with_extraction_on` times 120 reports with extraction on against 120 with it off
  in process: both p95 figures are under the 50 ms bound, on this loaded Linux machine, in a debug build.
- 102 daemon unit tests, 17 in `crates/events` and 67 in `crates/features` pass, and so do the other daemon suites: 8
  automatic, 7 of 8 recorder, 7 native, 6 login, on Linux with `cargo test -- --test-threads=1`.

Not verified:

- No live harness. No real Claude Code, Codex or Cursor process was run against this code; the payloads are shaped
  from the fixtures and the published documents, so a field these tools name differently would simply produce no
  record, or a `features-skipped`, rather than a wrong one.
- `tests/recorder.rs::a_hook_asks_the_daemon_how_long_input_has_been_idle` fails here for an environmental reason:
  this machine already runs an installed recorder holding 127.0.0.1:8765, and the test's `env_clear()` leaves no way
  to pick another port. Nothing else uses that port.
- The privacy proof covers one machine and these fixtures. A prompt or patch that the extractor never copies cannot
  leak from it, but the argument is tested, not proved; SQLite page bytes are searched at six characters, so a
  shorter run of text retained in a freed page would not be caught.
- The 25 ms wait was tested with the budget forced to zero, not by making the extractor genuinely slow; the hand-off
  of a worker that outlives its hook is exercised by that test only, and never under memory pressure or on a
  machine with fewer cores than this one.
- Upload was tested against the stand-in server only, so a real server's own decode, rate limits and storage of
  `feature.record` are unexercised, and nothing about what a dashboard would show with these records is built.
- Windows and macOS were not built, run or tested here.

## Adaptive measurement groundwork (v4 spec, built in shadow)

The [v4 specification](../Tandem_Adaptive_PRD_TRD.md) asks for a learned, calibrated measurement of productive work. What exists now is the machinery around such a model. No trained model exists, no real label exists, and the official figure is still `strict-v1`.

| Piece | Where | State |
|---|---|---|
| Exact weighted ledger (parts per million, prefix integral, one total split into lanes, global non-overlap) | `crates/engine/src/weighted.rs` | Built, 84 engine tests, mutation-checked |
| Feature record schema v2, local extractor, segmentation, evidence graph with task splitting and joining | `crates/features`, `crates/events` | Built, closed vocabulary only, privacy property tests |
| Opt-in extraction in the Claude Code, Codex and Cursor hooks (`tandem features on`, off by default) | `crates/daemon/src/features.rs` | Built. Nothing is read when it is off. Never run against a live harness |
| Inference interface, release digests, tree ensemble, isotonic and temperature calibration, metrics, HSMM (split at hard seams) | `crates/inference` | Built and tested on synthetic data only. No accuracy claim of any kind |
| Shadow weighted ledger (`learned-human-v1`), owner-only `GET /api/v1/experimental/time`, additive time fields, `metric_boundary` error | `crates/server/src/shadow.rs`, migrations 0014 and 0015 | Built. The only release is the strict baseline, so the stored shadow figure equals strict by construction |
| Hand-set estimate (`prior-v1`) beside the counted figure | `crates/engine/src/prior.rs`, the experimental route and card | Built. Uncalibrated, owner-only, never given to programs. Computed on read |
| Signed manifests (canonical JSON, Ed25519, key rotation and revocation, Merkle checkpoints), release and research registry, holdout budgets, candidate rule DSL, scheduler, evidence packs, operator `/ops` | `crates/manifest`, `crates/research`, `crates/research-jobs`, migrations 0012, 0013, 0016, 0017 | Built and tested with synthetic cases and one real chain of runs. No real candidate has been trained or approved |
| Auditor evidence requests, WakaTime read API, `/docs`, per-day credit chunks | `crates/server`, migrations 0010 and 0011 | Built, not run by a real plugin |
| Tool-call evidence from Codex and Cursor ([harness matrix](harness-matrix.md)) | `crates/daemon` | Built from published payload shapes, not live tools |
| Load generator, cost model and a measured small-scale run ([capacity](capacity.md)) | `crates/loadtest` | Run at 1/100 scale on one machine. Bottlenecks listed with reproductions and what was fixed |

`prior-v1` keeps counted time exactly as published and adds two things at weights chosen by hand: quiet gaps between your own work on one project (70% up to 5 minutes, 40% up to 10, 20% up to 15, nothing past that or across a lock, pause or switch), and agent runs you directed beforehand and checked afterwards (50%, or 80% if you then edited or tested that task's own work). No figure is ever more than elapsed time. The weights are guesses: no labelled data exists to test them.

[v4 audit](v4-audit.md) goes through the 78 acceptance cases one by one.

Whole-workspace test run on 7 December 2026: 911 passed, 1 failed. The failure is `a_hook_asks_the_daemon_how_long_input_has_been_idle`, which needs port 8765 and fails on a machine where a Tandem daemon already holds it.

## CI

`.github/workflows/build.yml` now runs the Rust tests with PostgreSQL, the dashboard checks and the new Docker build, and builds the recorder on Windows and macOS. All jobs passed on `35d304f` on 5 December 2026. The format check is pinned to rustfmt from Rust 1.99.1.

## Not done, and not something code alone can do

The order for getting to an easy install and a hosted beta is in the [launch plan](launch-plan.md).

These stay open until someone outside this repository acts or measures:

- Hack Club's approval of the productive-time definition and any allowance, and the weighted-project counting rule.
- Labelled data to calibrate any estimate. Sign in with Hack Club was confirmed working on the hosted app; the tests use a mock provider.
- macOS and old low-spec hardware tests (A02-A03, A62). The owner reported on 8 December that Windows works; no test record for A01 is in the repository. Signed and notarized installers.
- Browser pairing in a real browser on a desktop (run so far with a fake opener and the page's API calls).
- Reviewer-labelled accuracy data and paired reviewer studies (A63, A64, I46).
- Real invoices against the $500 monthly limit (A61, I42). The load tests ran on one computer: about 1,000 builders active at once kept up, 10,000 did not ([capacity](capacity.md)).
- 1,000 organizer-confirmed weighted projects (A66).
- The browser extension ([apps/browser-extension](../apps/browser-extension/README.md)) isn't in any browser store. Granting a docs or AI chat site, Firefox and Edge haven't been run.
- Windows browser hosts (registry keys), and screen lock detection on macOS and Windows.

## Connecting the evidence to the model input (2026-12-07 source audit)

The shadow pass built an evidence graph and extraction records, then handed the model neither. Fixed:

- **Model inputs** (`crates/server/src/projection.rs`, feature schema 2, 34 features): person, agent and unknown checks are separate; person and agent time include the overlap; focus, gap and file-change durations are real durations or `Missing`; the graph's task link and the extraction labels reach the model. A pass reads absence only from a lock, suspend, pause or idle report; before, "no presence report" was read as absence.
- **Release identity**: the model that decides a pass supplies the release id recorded for it. If it fails part way, the whole pass is decided again by the fallback and recorded as the fallback.
- **Repeated prompts**: from the third identical prompt, one counts only with desktop input in the last minute, and is otherwise kept with an unknown actor. This changes official counting: real repeats that were discarded now count, and so would an unmarked automated loop's repeats while the desktop shows recent input.
- **`prior-v1`**: the higher delegated weight needs an edit or test on that run's own task, not anywhere in the project.

Still not built on that date (see the next section for what has changed since):

- No trained model, so no signed-artifact loader, calibration or learned delegation. `signed_release` returns nothing.
- No dataset registry, training job or artifact intake caller: they need consented labelled sessions.
- Recalculation still reads a member's whole history, one member at a time. No checkpoints, incremental graph or parallel workers.
- `prior-v1` is still computed when its owner asks. Storing it would add work to every recalculation to save it on a rarely read page.

## Model pipeline, delegated shadow and incremental counting (2026-12-08)

Built:

- **Signed model bundles**: loader, golden replay, synthetic training pipeline and `export-features` ([how](model-pipeline.md)). A synthetic model has run end to end; nothing is known about real accuracy.
- **Delegation-inclusive experiment** (`learned-delegated-v1`): computed when its owner asks, cached until its inputs change, never counted. A lock stops human credit, not observed agent execution.
- **Checkpointed counting and parallel workers**: the published count resumes from a quiet stretch and equals a full replay in the parity tests. A night with the screen locked can be such a stretch.
- **Offline replay** of one person's events, including events read from local agent logs. It found a defect: quiet execution was credited as the person's own time in the delegation experiment. Fixed, with a test.
- **Concurrency benchmark** ([results](capacity.md)): 1,000 active builders keep up with the default 2 workers once credit is stored by the hour and unread experiments are skipped; 10,000 do not; 50,000 collapsed on one machine.
- **A bound on the experiments**: no model may give the person time farther than ten minutes from something they did. Replaying the owner's agent logs showed a model otherwise claiming far more than the logs hold near any input.
- **Measurement fixes after an engineering audit**: observation is kept apart from permission to infer; credit is cut at the exact bounds; delegated time rests on the linked task's own execution; typing later no longer counts as evaluating; device lock, sleep and pause no longer end each other; a one-person model serves only named members; cached experiments are checked by an evidence revision; day scoring judges only labelled time. Each has a regression test. Not addressed: prompt authorship, a task-level bound on slow agents, separate calibration per lane, incremental features, and priority scheduling beyond a configurable recount wait.
- **A model may set the official hours** (`TANDEM_OFFICIAL_MODEL`, policy `model-v1`) only when the release registry
  approved it. A synthetic or one-person model cannot, except on a server bound to `127.0.0.1` that asks for it.
  Partial credit is stored as weighted intervals and every reader takes its share
  ([details](model-pipeline.md#letting-a-model-set-the-official-hours)).

| Plan item | Evidence level | What is missing for the next one |
|---|---|---|
| Signed loader and release gating (F01) | E3, integrated test with a made-up model | E5: a model trained on consented, labelled sessions |
| Delegated inference path (F02-F07) | E3 | E5 for accuracy, E6 for any counted use |
| Checkpoints, workers, lazy cache (F12) | E3, plus the local benchmark | A hosted run on separate machines |
| Incremental features and graph, dependency tracking (F08, F09) | E0-E2: only the strict count resumes | Experiments still replay the whole history |
| Recorder authorship signals (F10), remote sessions (F11) | E0 | Design and real devices |
| Artifact intake from research jobs (F13) | E2: intake code has no caller | Wiring, then labelled data |
| Autonomous generate, train, score and shadow-serve cycle on made-up days (`research/cycle.py`) | E2: it runs end to end and keeps its lineage | It does not use the research job scheduler or registry, and says nothing about real work |
| Audit reclassification (F14) | E0 | |

Waiting on someone or something outside the repository: labelled sessions from enough people to split by person,
macOS and low-spec tests (the owner reported Windows working on 8 December), and the organizer's approval before
delegated time counts. Until people can be labelled, `research/personal.py` trains a model on the owner's own
sessions, marked personal and never counted ([model pipeline](model-pipeline.md)).

