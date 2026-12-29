# Security policy

This page covers vulnerability reporting, security controls and known weaknesses in Tandem. It covers the current code on `main`.

## Reporting a vulnerability

Report privately. Do not open a public issue or post the details anywhere public first.

1. Open the repository on GitHub: `https://github.com/fazin-ahamed/tandem`.
2. Go to **Security**, then **Report a vulnerability**. The direct form is `https://github.com/fazin-ahamed/tandem/security/advisories/new`.

This uses GitHub's private vulnerability reporting. The repository owner has to turn it on in the repository settings (Settings, Code security, Private vulnerability reporting). Until that is on, the form does not open. If the form does not open, open a public issue that says only that you need a private channel. Put no details in it.

Please:

- Describe the problem, the file or endpoint involved, and the steps to reproduce it.
- Test only against your own copy of Tandem (see `deploy/` and `CONTRIBUTING.md`) or against accounts you own. Do not test other people's accounts, and do not run load or denial-of-service tests against any hosted service.
- Leave out real personal data. Use test handles and test events.

## Supported versions

| Version | Status |
| --- | --- |
| `main` branch | The code the hosted beta runs. Fixes land here. |
| Latest `v3.*` release | The recorder builds. Pre-releases are unsigned. |

## Scope

In scope: the code in this repository, including `crates/` (recorder, server, engine, events), `apps/dashboard`, `apps/browser-extension`, `migrations/`, `deploy/`, `packaging/`, the VS Code extension in `poc/vscode/`, and the workflows in `.github/`.

Out of scope:

- Third-party services and products: GitHub, Hack Club Auth, Google Cloud, the editors and agent tools that Tandem connects to. Report those to their owners.
- Physical access, social engineering, and spam.
- Denial-of-service tests against any hosted service.
- Anything that needs a program already running as your user on your computer. This is a known limit (see below). Bugs that make that case worse are still in scope.

## What to expect

- We will read every report and reply when we can. **No response time is promised**, because the owner has not agreed to one.
- Please ask us to keep the report private until a fix is ready. No disclosure date is promised.
- There is no bug bounty and no reward is offered.
- Nothing in this repository shows an independent security audit, and no certification is claimed.

## Security design

Each item names the code that does the work.

**Sign-in and sessions**

- Sign-in codes are random, 256-bit, single-use, and expire after 15 minutes. Only their SHA-256 digest is stored (`crates/server/src/accounts.rs` `invite` and `login`; `crates/server/src/auth.rs` `new_secret` and `digest`).
- Browser sessions use the cookie `tandem_session`, which is `HttpOnly`, `SameSite=Lax`, `Path=/`, and `Secure` on HTTPS. Sessions last 30 days, and only the digest is stored (`accounts.rs` `cookie`, `start_session`, `SESSION_DAYS`).
- Every write made with a session cookie must send an `Origin` header that matches the server's origin exactly. That is the CSRF defence (`auth.rs` `require_same_origin`, called from `from_request_parts`).
- Each credential is limited to its purpose. A session can do everything a member can do. A device key can only send events, list project names and read the leaderboard any member can see. An app token can only read what its grant allows (`auth.rs` `Credential`, `reader`, `member`, `member_or_computer`).

**Device keys (your computers)**

- A pairing code is single-use and expires after 10 minutes, or 2 minutes when started in the browser. The browser flow binds the code to a PKCE challenge (`accounts.rs` `pairing_code`, `browser_code`, `register`).
- The device key is 256 random bits with a `tdd_` prefix. The server stores only its digest, and a revoked key stops working at once (`auth.rs` `Prefix`, `from_request_parts`; `accounts.rs` `revoke_device`).
- On the computer, the key goes to the system credential store (Windows Credential Manager, macOS Keychain, Linux Secret Service) when one is present. Otherwise it stays in the journal file, which is private to your user (`crates/daemon/src/secrets.rs`, `save`, `choose`).
- The browser pairing flow uses a loopback redirect to 127.0.0.1, a random state and PKCE. The verifier never leaves the recorder process (`crates/daemon/src/login.rs` header; `crates/server/src/accounts.rs` `register`).

**OAuth for developer apps**

- Redirect URIs must match exactly. They must be `https`, or `http` on 127.0.0.1 for native apps, with no fragment (`crates/server/src/oauth.rs` `valid_redirect`).
- PKCE with `S256` is required. Plain challenges are refused (`oauth.rs` around line 213).
- Authorization codes last 5 minutes. Access tokens last 30 minutes. Refresh tokens rotate on every use. If a refresh token comes back after it was used, the grant is revoked (`oauth.rs` `token`, the refresh branch around lines 470 to 490).
- Client secrets are stored as digests (`oauth.rs` `create_app`, `token`).
- Members can revoke any grant at once (`oauth.rs` `revoke_grant`). Settings shows app reads from the past 90 days. The log keeps the app name after revocation (`crates/server/src/time.rs` `log_access`, `crates/server/src/access_log.rs`).

**Sign in with Hack Club (optional)**

- Off unless the server has both a client ID and a secret (`crates/server/src/hackclub.rs` header; `crates/server/src/main.rs` options).
- The sign-in attempt is bound to the browser that started it with a cookie whose digest is stored. A link planted by someone else cannot sign this browser in (`hackclub.rs` header).
- The ID token is checked: RS256 only, a cached key named by its `kid`, issuer, audience, expiry and issue time (`hackclub.rs` `verify`, around line 224). Besides the handle made from a name, only the subject, issuer and verification fields are stored (`migrations/0002_hackclub.sql`).
- Tandem requests `openid`, `profile`, `slack_id` and `verification_status`. The Slack ID is used once to look the display name up on Cachet (`hackclub.rs` `slack_name`): the ID is checked before it goes in the path, the reply is size limited, and what comes back is stored as the shown name only after control and invisible characters are removed and it is cut to 80 characters (`shown_name`), and becomes a handle only after being reduced to `a-z`, `0-9` and `-`. When Hack Club sign-in is enabled and linked, export, account deletion and disconnecting Hack Club require a session less than 10 minutes old. Reauthentication sends `prompt=login` and checks that the same linked identity returns (`accounts.rs` `recent_sign_in`, `hackclub.rs` `land`).

**Webhooks and SSRF protection**

- Each request is signed with `v1=HMAC-SHA256(secret, timestamp + "." + body)` (`crates/server/src/webhooks.rs` `signature`).
- Before sending, the server resolves the host and refuses any address that is not public. It refuses private, loopback, link-local and similar ranges (`webhooks.rs` `is_public`, `check_url`).
- The connection is pinned to the addresses that were checked, so DNS cannot change between the check and the send. Redirects are off, proxies are off, the timeout is 10 seconds, and `https` is required (`webhooks.rs` `send`, `TIMEOUT`).
- The response body is never read.

**Rate limits**

- Token buckets, in memory, per process. There are four classes: everything (1000 per second, burst 200), sensitive sign-in and registration (one per 3 seconds, burst 20), each device key or app token (2 per second, burst 120), and each client address (20 per second, burst 100). Keys are hashed before they are stored in memory (`crates/server/src/limits.rs` `Limits::default`, `take`, `client`, `sensitive`).
- The client address comes from the TCP peer. Behind a proxy, the last `X-Forwarded-For` entry is used, but only with `--client-address forwarded` or `TANDEM_CLIENT_ADDRESS=forwarded` (`crates/server/src/main.rs` `Serve`).

**HTTP headers and host checks**

- Every response from the API sets `Cache-Control: no-store`, `X-Content-Type-Options: nosniff`, `Referrer-Policy: same-origin`, `Content-Security-Policy: default-src 'none'; frame-ancestors 'none'; base-uri 'none'`, and `Strict-Transport-Security` when the origin is HTTPS (`crates/server/src/lib.rs` `guard`).
- A request whose `Host` header is not the server's own host is refused, except the health checks `/health` and `/healthz` (`lib.rs` `guard`).
- Dashboard pages send their own policy, with `frame-ancestors 'none'`, `base-uri 'self'`, `object-src 'none'` and `form-action 'self'` (`lib.rs` `PAGE_CSP`, `page_headers`). The dashboard build adds a stricter policy as a meta tag, with `default-src 'self'` and a script hash list (`apps/dashboard/vite.config.ts`).
- The request body is capped at 1 MiB (`lib.rs`, `DefaultBodyLimit::max`). A batch holds at most 200 events (`crates/server/src/ingest.rs` `MAX_BATCH`).
- The server listens on `127.0.0.1:8080` by default. Plain HTTP is allowed only on 127.0.0.1 (`crates/server/src/main.rs` `Serve`, line 167).

**Event checks (what the server accepts)**

- Envelopes and payloads reject unknown fields (`crates/events/src/lib.rs` `Envelope`, `payload.rs` `body!`, both `deny_unknown_fields`).
- Every string is from a restricted alphabet with a length limit. None of the alphabets allow a slash, so a path cannot fit (`crates/events/src/text.rs`).
- Event types and the values in their payloads come from closed lists (`crates/events/src/payload.rs`).
- The member comes from the device key, never from the payload. Events for a project you do not own are rejected (`crates/server/src/ingest.rs` `batch`).
- Events older than 30 days, or more than the clock tolerance in the future, are rejected (`ingest.rs` `BACKFILL_MS`, `batch`).

**The local recorder and its loopback server**

- The loopback server listens only on `127.0.0.1`, checks the `Host` header and requires a key on every route. Only `POST /t3/recovery` responds with CORS headers, exclusively for `t3code://app` on the numeric loopback host. T3 Desktop strips the origin and fetch metadata headers on production loopback requests. For that case the recorder accepts only the frontend's plain-text format without a referrer or fetch metadata. It rejects any explicit origin other than `t3code://app`, including `null`. Both formats require a separate, revocable desktop key. It accepts a consent check or a bounded private interaction and gives no access to journal contents, admin or editor routes.
- Three keys are derived from a per-computer secret: one for the VS Code extension, one for WakaTime plugins, and one for the `tandem` command. They are compared without stopping at the first difference (`local.rs` `Keys::of`, `same`).
- The VS Code extension reads its key from `editor.code`, which is written with mode 0600 (`crates/daemon/src/main.rs` `write_private`).
- The journal folder is mode 0700 and the file 0600. `secure_delete` is on (`crates/daemon/src/store.rs` `private_folder`, `private_file`, `open`).
- A hook prints nothing, except the empty JSON reply that Cursor and Gemini need. Panics inside a hook are caught, so a hook does not crash the tool that called it (`crates/daemon/src/main.rs` `hook`).

**Browser native messaging and the extension**

- The native host `surf.fazin.tandem` only starts for the two extensions that setup names: the Chrome extension ID that the manifest's public key fixes, and `tandem@fazin.surf` for Firefox (`crates/daemon/src/native.rs` `CHROME_ID`, `FIREFOX_ID`, `chrome_origin`; `crates/daemon/src/browser.rs` writes `allowed_origins` and `allowed_extensions` for only those IDs).
- Requests are parsed strictly. Unknown fields, wrong types and URLs are refused. A preview request carries only a port number, which the recorder maps to a project itself (`native.rs` `parse`, header comment).
- The extension asks for no broad host permissions. Localhost is listed, and each docs or AI site is an optional permission that you grant (`apps/browser-extension/src/manifest.ts` `PERMISSIONS`, `optional_host_permissions`; `src/lib/probe.ts` `LOCAL_MATCHES`).
- The content script reads no page content and sends no URL (`apps/browser-extension/src/entrypoints/probe.content.ts` header and body).
- The extension makes no network requests of its own. It talks only to the native host.

**Database and deployment**

- Queries use bound parameters. Two places build SQL text with `format!`, and each puts in only a constant, with every value bound (`crates/server/src/webhooks.rs`, `time_updated` and `mapping_updated`).
- The Compose file for v3 keeps PostgreSQL off the public network (no published port), runs the API container as read-only, and runs the API as UID 65532 (`deploy/v3/compose.yaml`, `deploy/v3/Dockerfile`).
- Caddy terminates HTTPS in front of the API (`deploy/v3/Caddyfile`).
- The account deletion journal uses a local folder or a Cloud Storage prefix, with one record per deleted account. The server checks that the journal belongs to the database and replays its deletions during startup (`crates/server/src/journal.rs`, `Journal::open_location`, `record`).

**Release verification and dependency checks**

- The release workflow builds the recorder for Linux, macOS and Windows. It writes `SHA256SUMS`, attests the archives and checksums with GitHub's build provenance, and creates a draft release that a person must publish. Third-party actions are pinned to commit SHAs (`.github/workflows/release.yml`).
- The binaries are **not code-signed and not notarized**. The release notes say so.
- `packaging/install.sh` checks the archive's SHA-256 against `SHA256SUMS` before it unpacks anything. `packaging/README.md` shows how to verify with `gh attestation verify`.
- CI runs `cargo fmt --check`, `cargo test --locked`, `cargo-deny --locked check` (with its binary checked against a pinned SHA-256), `pnpm audit --prod --audit-level high` and a gitleaks secret scan (`.github/workflows/build.yml`). These jobs have not run on GitHub yet. `deny.toml` fails on any advisory and any yanked crate.

## Known weaknesses

1. **Rate limits are per process and in memory.** Each instance counts on its own (`limits.rs` header). The numbers do not match the planned ones in PRD section 14.3, which suggested 60 requests a minute and 2,000 events a minute per device. The code allows 120 requests per device key in a burst, refilling at 2 a second.
2. **Sign-out covers one session.** `logout` deletes the current session only. There is no list of sessions and no "sign out everywhere" (`crates/server/src/accounts.rs` `logout`). A stolen cookie works until it expires after 30 days or until the member deletes the account.
3. **Device keys never expire.** Removing one is manual, in the dashboard. `tandem unpair` and `tandem uninstall` remove the key from the computer but do not revoke it on the server (`crates/daemon/src/upload.rs` `unpair`; `crates/daemon/src/setup.rs` `unpair_for_uninstall`).
4. **Webhook signing secrets are kept in plain text.** Each delivery is signed with the secret, so the server needs it (`migrations/0001_v3.sql`, `webhooks` table; `crates/server/src/webhooks.rs` `create`, around line 426). Anyone who can read the database can forge webhooks to the app.
5. **Dashboard styles allow inline styles.** `apps/dashboard/vite.config.ts` sets `style-src 'self' 'unsafe-inline'`.
6. **Local keys share a trust boundary with the journal.** The three local keys are derived from a secret kept in the same SQLite file (`crates/daemon/src/store.rs` `meta`; `crates/daemon/src/local.rs` `Keys::of`). Any program running as your user can read the file and call the local server. The same is true of your files. Tandem does not defend against that.
7. **The device key sits in the journal on computers without a keyring** (`crates/daemon/src/secrets.rs` `save`). It is protected only by the file's mode 0600.
8. **Native messaging trusts the browser's origin argument.** Any program that runs `tandem` with the right origin can send activity requests (`native.rs` `chrome_origin`). Those requests only add time to your own journal, and the host sends back only status.
9. **Hooks can wait on the journal lock.** The SQLite busy timeout is 1.5 seconds (`store.rs`, `busy_timeout`). PRD section 12.3 asked for a 50 ms target. This is not met.
10. **Server logs can carry error text.** Database errors are logged with their message (`crates/server/src/error.rs`, `From<sqlx::Error>`). The code does not check that the text holds no personal data.
11. **No SBOM and no code signing.** CI scans for secrets with gitleaks (`.github/workflows/build.yml`). Release binaries are unsigned.
12. **No independent audit.** Nothing in the repository shows one.
13. **Client address behind Caddy needs verification.** The `forwarded` mode uses the last `X-Forwarded-For` entry (`crates/server/src/limits.rs` `client`). Confirm header handling in a running Caddy deployment.

## What this page does not claim

It does not claim compliance with any law, regulation or standard. It does not claim a certification. It does not claim that a person is at the keyboard, that a recorder cannot be modified, or that the server can detect false time. It does not claim encryption at rest for the database.
