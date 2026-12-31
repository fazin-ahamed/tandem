# @tandem/sdk

TypeScript client for the Tandem API: a builder authorizes your app to read their tracked hours, you read them, and
Tandem can send signed webhooks when they change.

> **Private. Not published.** `"private": true` keeps this package off npm. It is AGPL-3.0-only (see the repo LICENSE).
> Nothing here reserves or claims a public package name.

- Node 22 or later, and other server runtimes with `fetch`, Web Crypto and `AbortSignal.any`.
- Zero runtime dependencies. Types are generated from `apps/dashboard/openapi.json` with openapi-typescript.
- Responses keep the server's snake_case field names (`total_seconds`, `policy_id`). They match the OpenAPI document.

## Quickest start: one API key

Like Hackatime, a single key is enough to send and read your own time. Make one in Setup under "Use an editor plugin
instead", then:

```ts
import { TandemKey } from '@tandem/sdk';

const tandem = new TandemKey({ baseUrl: 'https://tandem.fazin.surf', apiKey: process.env.TANDEM_KEY! });
const { seconds, text } = await tandem.today(); // counted time so far today, "1 hr 30 mins"
const week = await tandem.summaries({ from: '2026-11-01', to: '2026-11-07' });
await tandem.heartbeats([{ time: Date.now() / 1000, project: 'orchard' }]);
```

The same key works as `api_key` in `~/.wakatime.cfg`, and `api_url` can be Tandem's address, `/api/hackatime/v1` or
`/api/wakatime/v1`: all three reach the same routes, so a Hackatime setup moves over by changing one line. A key
reads only its owner's time. An app that reads other people's hours uses the OAuth flow below.

## Quickstart

```sh
pnpm install
pnpm build          # tsc to dist/
pnpm test           # unit tests: mocked fetch, error mapping, retries, webhook vectors
pnpm generate      # regenerate src/generated/schema.ts after the OpenAPI document changes
pnpm test:contract  # starts a real tandem-server against a throwaway database (see below)
```

```ts
import { Tandem } from '@tandem/sdk';

const tandem = new Tandem({ baseUrl: 'https://tandem.example', accessToken: userAccessToken });
const projects = await tandem.projects.list();
const time = await tandem.projects.time(projects[0].id, {
  from: '2026-11-01T00:00:00Z',
  to: '2026-12-01T00:00:00Z',
});
if (time.total_seconds === null) {
  // No usable records. This is not zero: show "no data", not 0 hours.
} else if (!acceptedPolicies.has(time.policy_id)) {
  throw new Error('Unsupported policy');
} else {
  const hours = time.total_seconds / 3600;
}
```

## Connecting a user (authorization code + PKCE)

1. `const { url, state, codeVerifier } = await tandem.oauth.authorizeUrl({ clientId, redirectUri, scopes })`.
   Store `state` and `codeVerifier` in the user's session. Redirect the user to `url`.
2. On the callback, `const { code } = tandem.oauth.parseCallback(callbackUrl, { state })`. This throws if the user
   declined or the state does not match.
3. `const tokens = await tandem.oauth.exchange({ clientId, code, redirectUri, codeVerifier })`.

Scopes: `profile:read`, `projects:read`, `time:read`, `measurements:create`, `analytics:read`, `evidence:read`, `identity:read`. With `identity:read`, `GET /api/v1/me` also returns `hackclub.subject`, Hack Club's ID of the member's linked account, so a program that signed the person in with Hack Club can match them to their hours.

### Tokens: persist the rotated refresh token

- The access token lasts 1800 seconds.
- `oauth.refresh()` returns a **new refresh token**, and the old one stops working at once. Save both new tokens
  before you use the new access token. If you lose the new refresh token, the user has to connect again.
- Reusing an old refresh token **revokes the whole grant**: every access and refresh token from it stops working.
  Do not retry a refresh. The SDK never retries refresh, exchange or revoke.
- `oauth.revoke({ clientId, token })` ends the grant behind any of its tokens.
- Authenticated requests bind the token generation at invocation. If `setAccessToken()` swaps the token before a call
  settles, the SDK returns `authorization_changed` instead of retrying under the new account or displaying an old
  account's response. A write might already have committed under the original grant. Reconcile it using the original
  authorization and stable request key, not the newly selected account.
- The per-attempt timeout covers reading the body as well as receiving response headers. Retry rules remain unchanged:
  a read or idempotent write can retry within the configured limit, whereas token exchange and refresh never retry.
  Once HTTP error headers arrive, their status and `Retry-After` still apply if the diagnostic body is interrupted;
  explicit caller cancellation remains terminal.

### Confidential apps (client secret): server only

`clientSecret` is accepted only on a server. The SDK throws `browser_refused` when it detects `window`, `document`
or a worker global. Never put a client secret in browser code, a native app or a mobile app. Those are PKCE-only
clients, which do not send a secret.

## Measurements

```ts
const pinned = await tandem.measurements.create({
  projectId,
  from: '2026-11-01T00:00:00Z',
  to: '2026-12-01T00:00:00Z',
  expectedRevision: revisionYouRead, // optional: 409 revision_changed if the figure moved
  idempotencyKey: `order-${orderId}`, // keep it stable across your own retries
});
const evidence = await tandem.evidence.summary({ measurementId: pinned.id });
```

Without `idempotencyKey` the SDK sends a random key, which protects retries inside one call only. Pass your own to
make a retry after a crash return the same measurement. A reused key with a different request gets 409
`idempotency_mismatch`. A replay returns 201 with the same record.

### What changed between two pinned totals?

Pass the project, revision and measurement ID you already know for each pin. Do not pass cached responses.
The call reads each aggregate separately using the same OAuth access token (`time:read`). The server checks the
member, creating grant, visible project and expiration for each. No evidence request or owner-approved detail is
read, and a failed read returns no partial result. If the token changes mid-call, retry the whole comparison.

```ts
const change = await tandem.measurements.compare(
  { measurementId: first.id, projectId, revision: first.revision },
  { measurementId: next.id, projectId, revision: next.revision },
);
if (change.state === 'comparable') {
  // Going from 1,999 ms to 2,001 ms: +2 exact milliseconds, but the two displayed seconds differ by +1.
  console.log(change.changeMilliseconds, change.displayedChangeSeconds, change.coverage);
}
```

The actual millisecond window, project, policy ID and digest, metric definition, and estimator version must match.
The authenticated measurement adds `from_ms` and `to_ms` from the stored pin, including older records. Older
server responses without these fields abstain rather than guess from the whole-second display. Pending, unknown,
expired and inconsistent evidence yields no number. `limited` comparisons are labeled, and changes in coverage
are not time differences. This is the net difference between two snapshots, not an explanation, a fraud finding
or a change to official hours. Parallel projects are not a reason to flag anyone. A fresh read cannot retract a
copy already exported. The two GETs are independently authorized, not a single database transaction.

### Is enough of a proposed claim new?

Use `tandem.measurements.joint(prior, proposal, requiredMs)` for one member, organizer and project.
Supply a complete, trusted list of up to nine previously accepted full allocations plus one proposal.
Each `FullClaimPin` has `measurementId`, `projectId`, `revision` and `allocatedMs` (the entire exact
eligible amount, also for the proposal). Pass a positive integer requirement in milliseconds.
Use a dedicated client bound to the signed-in member and program. The SDK cannot detect omitted allocations.

The SDK reads every aggregate anew under the same access token. All must be supported, current, final,
unexpired and comparable down to project, metric, policy, estimator, revision, cutoff and input digest.
A failed read or identity mismatch throws. Partial allocation, stale or incompatible facts and inconsistent
totals yield `unresolved`. For comparable totals the answer concerns credit outside the **union** of prior
windows. `established` means every possible allocation meets the requirement. `not_enough_new` means
none does. `unresolved` also covers a range that crosses the threshold. None implies dishonesty.

Reads are independently authorized. The method returns no schedule and awards nothing.
[The PostgreSQL example](examples/reserve-full.ts) holds an entire amount only after separate program
approval. Restrict its writes to the program, keep immutable bindings and append-only allocations, and
serialize every writer by scope and generation. A program needs its own authenticated membership checks,
appeal process and fresh authorization before an award. A remote grant can change after any HTTP read.

## Evidence requests

On a server with the scoped review pilot, an app may explicitly request `evidence:continuity` alongside
`time:read`, `measurements:create` and `evidence:read`. This optional scope allows the server to check
up to 60 seconds of prior focus, edits and interruptions for the selected project when pinning.
It is omitted from the SDK default scope list. The owner must still approve the fixed question separately.
No prior activity is added to the pin or returned by this check.

A program asks the owner of one of its pins for the evidence behind a figure. `requestKey` is yours, and repeating it
for the same app and pin returns the request made first, so a retry after a lost response opens nothing new.

```ts
const asked = await tandem.evidence.requests.create(pinned.id, {
  requestKey: `hackathon-42-${pinned.id}`,
  purpose: 'verification',
  extra: ['intervals'], // waits for the owner; the summary and sample come back without approval
});
const answered = await tandem.evidence.requests.get(asked.id);
```

`answered.status` is `ready`, `awaiting_owner`, `denied` or `expired`. `seed_commitment` is published at request time,
and `seed` arrives with the result, so you can check the sample was drawn before the answer. The owner's own list and
their approval are session-only routes (`GET /api/v1/evidence-requests`, `POST /api/v1/evidence-requests/{id}/decision`)
and have no SDK method: they happen in the dashboard.

For a small reviewer view, read the same request by exact pin. The SDK adds no new route or scope and does not cache the result:
```ts
const review = await tandem.evidence.requests.review({
  requestId: asked.id, measurementId: pinned.id, projectId, revision: pinned.revision,
});
```
`pinnedSeconds: null` means unavailable. `sample.selectedForReview` is a sampling choice (it can be the longest interval), not a fraud finding. `disclosedFindingRows` is null unless findings were requested, disclosed, and approved until a future time. Zero means the authorized response included an empty list. Findings are not verdicts. A baseline sample can be readable while extra fields await approval. Refetch before display; revocation cannot erase an already exported copy.

## Webhooks

`webhooks.verify()` checks the signature over the **raw** request body. Parsed JSON will not verify.

```ts
const event = await webhooks.verify({
  headers: request.headers,
  body: rawBody, // string or Uint8Array, exactly as received
  secret: webhookSecret, // whsec_... shown once when the webhook was created
});
```

- Headers: `Tandem-Delivery` (the event `id`), `Tandem-Timestamp`, `Tandem-Signature` (`v1=` + hex HMAC-SHA256 over
  `timestamp + "." + body`).
- The timestamp must be within 300 seconds of now (`toleranceSeconds` changes that).
- The SDK does not remember delivery ids. Dedupe on `event.id` yourself, because a replay inside the window passes
  the signature check.
- Types: `project.time.updated`, `project.mapping.updated`, `measurement.superseded`, `grant.revoked`, `ping`. Any
  other type is verified and returned as `UnknownWebhookEvent` with unchecked data.

## Errors

Every failure is a `TandemError` with a stable `code`, plus `status`, `requestId` (only if the server sends an
`x-request-id` header, which it does not today) and `retryAfterSeconds`. `message` never contains tokens or bodies.
Codes include `not_found`, `unauthorized`, `forbidden`, `rate_limited`, `revision_changed`, `invalid_grant`,
`timeout`, `network`, `aborted` and `redirect_refused`.

## Transport rules

- Timeout per attempt (default 10 s). Pass `signal` or `timeoutMs` on any call.
- Redirects are never followed, so `Authorization` cannot reach a second host.
- Retries (default 2 extra attempts, exponential backoff with jitter) only for GET, and for POST with an idempotency
  key. Retried on network errors, timeouts, 429, 502, 503 and 504. `Retry-After` is honored. A wait longer than 30 s
  is not taken: the error is thrown with `retryAfterSeconds`.
- Base URLs must be https, or http on `localhost`, `127.0.0.1` or `[::1]`. A base URL with a path, query or
  credentials is refused.

## Server example

`examples/server.mjs` connects, handles the callback, reads hours with policy checks, and verifies webhooks. It uses
`node:http` and this SDK only.

```sh
pnpm build
TANDEM_BASE_URL=http://localhost:8080 TANDEM_CLIENT_ID=... TANDEM_CLIENT_SECRET=... \
TANDEM_REDIRECT_URI=http://127.0.0.1:3000/callback TANDEM_WEBHOOK_SECRET=whsec_... pnpm example
```

## Contract test

`pnpm test:contract` builds `crates/server`, creates a uniquely named database on the PostgreSQL server in
`TANDEM_TEST_DATABASE_URL` (an admin URL, never printed), migrates it, starts `tandem-server serve` on a free loopback
port, runs the consent flow and the SDK calls against it, then stops the server and drops the database. It never
touches Docker or other databases. Set `TANDEM_SKIP_BUILD=1` to skip the cargo build.

## Differences from the PRD

The server is the contract. Where Tandem's PRD section 16 and the real server differ, this SDK follows the server:

- Field names are snake_case (`total_seconds`, `policy_id`), not camelCase.
- Lists are plain arrays, not `{ items }`. There are no cursors.
- The consent screen is the dashboard route `/oauth/authorize`. `/api/v1/oauth/authorize` returns JSON for it.
- Webhooks are created and listed in the dashboard (session only). The SDK verifies them and does not create them.
- Webhook headers are `Tandem-Delivery`, `Tandem-Timestamp` and `Tandem-Signature`, and the body has `id`, `type`,
  `created_at` and `data`.
- Token and revoke endpoints are form-encoded, with RFC 6749 error bodies (`{ "error": "invalid_grant" }`), not
  problem+json.
- Errors are problem+json with `code`, `status` and `detail`. No request id is sent.
- There is no `POLICY_BOUNDARY` error, and time results have no `evidence_url`. Use `evidence.summary()`.
  Date-only strings are refused by the SDK, not guessed.
- Measurements use `Idempotency-Key` (optional on the server) and return 201 on replay.
- Not implemented here: `/stream`, `/export`, `/account`, the owner's evidence-request list and decision (session
  only), `/public/{handle}`, Hackatime compatibility, and webhook management.

## Layout

- `src/` the SDK. `src/generated/schema.ts` is generated from the OpenAPI document. Do not edit it by hand.
- `test/unit/` mocked-fetch tests. `test/contract/` the live server test, run by `scripts/contract.mjs`.
- `examples/server.mjs` the Node example.
