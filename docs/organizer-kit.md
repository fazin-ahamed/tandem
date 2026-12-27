# Organizer integration kit

For a program that wants to pay out, rank or review on tracked hours (a YSWS, a hackathon, a grant). Tandem keeps
the hours, the program asks the member for permission, and the program keeps a record it can show a reviewer.
Beta. The API is in `apps/dashboard/openapi.json`; the TypeScript client is `sdk/typescript`.

## What the program gets

| Need | How |
| --- | --- |
| Count project time on the server, not from a screenshot | `GET /api/v1/projects/{id}/time` with the member's OAuth token (`time:read`). One figure, with `policy_id`, `revision` and `status`. |
| Know who it is | Sign the person in with Hack Club yourself, then ask the member for `identity:read`. `GET /api/v1/me` returns `hackclub.subject` (Hack Club's own ID), `verification_status` and `ysws_eligible`. A handle is not an identity. |
| A snapshot that will not move | `POST /api/v1/measurements` (`measurements:create`) pins the figure with the ledger revision. It keeps that figure for 90 days even if later activity changes the live one. |
| A retry that cannot double up | Send an `Idempotency-Key` per submission. A replay returns the same record. A reused key with another request is a 409. |
| Evidence a reviewer can read | `GET /api/v1/measurements/{id}/evidence` (`evidence:read`): why time counted or did not, by reason. Extra detail (intervals, devices, findings) is asked for with an evidence request and waits for the member to approve. |
| To hear when a figure changes | Signed webhooks: `project.time.updated`, `measurement.superseded`, `grant.revoked`. Verify the signature over the raw body and dedupe on the delivery id. |

## Authentication and authorization

- **Apps** are registered by a signed-in member under Developers (`POST /api/v1/apps`). A server app is confidential and
  keeps its secret on the server. A browser or native app uses PKCE alone.
- **The member approves each app**, picks the scopes and can limit it to named projects. The app sees nothing else. Every
  read lands in the member's access log for 90 days, and revoking the grant stops it at once.
- Scopes: `profile:read`, `projects:read`, `time:read`, `measurements:create`, `analytics:read`, `evidence:read`,
  `identity:read`. Ask only for what you use.
- An app never gets another member's data, never sees events, prompts or file names, and cannot read the experimental
  figures. Only the strict official policy is served to apps.
- A reviewer is a person of yours, not a Tandem account. They read what your server stored from the evidence call. If
  they need more, your server files an evidence request and the member decides.

## The submission flow

1. The member signs in to your program with Hack Club, then connects Tandem (authorization code with PKCE; the SDK has
   `oauth.authorizeUrl`, `parseCallback` and `exchange`). Ask for `identity:read` as well.
2. On submit, your server reads `GET /api/v1/me`. Match `hackclub.subject` to the person who signed in. Stop if it
   differs, if the link is missing, or if `ysws_eligible` is `false`.
3. Read the figure for the project and range. Refuse a `policy_id` you do not accept. A `null` total is "no usable
   records", never zero.
4. Check your claims table for repeated allocation of the same credited work. Parallel projects may share dates. See Duplicate credit below.
5. Pin with `expectedRevision` set to the revision you read and an idempotency key of `submission-<id>`.
6. Store the measurement id, total, policy, revision and the evidence summary with the submission. That is the reviewer's
   record, and it does not change.
7. Subscribe to `measurement.superseded` if you want to know when the live figure has moved since the pin. The pinned
   record still stands.

`sdk/typescript/examples/organizer.mjs` does steps 2 to 6 in about sixty lines. It has been syntax-checked and its calls
match the SDK; it has not been run against a hosted server in this repository's tests.

### Samples for common frameworks

Each one is the same three calls: read `/me`, read the figure, pin it. Use the SDK from any Node server.

```js
// Express
app.post('/submit', async (req, res) => {
  const tandem = new Tandem({ baseUrl: BASE, accessToken: await tokenFor(req.session.user) });
  const me = await tandem.me.get();
  if (me.hackclub?.subject !== req.session.hackClubId) return res.status(403).end();
  const live = await tandem.projects.time(req.body.projectId, { from: START, to: END });
  const pinned = await tandem.measurements.create({ projectId: req.body.projectId, from: START, to: END,
    expectedRevision: live.revision, idempotencyKey: `submission-${req.body.id}` });
  res.json({ measurement: pinned.id, seconds: pinned.total_seconds });
});
```

```ts
// Next.js route handler (app/api/submit/route.ts)
export async function POST(request: Request) {
  const { projectId, id } = await request.json();
  const tandem = new Tandem({ baseUrl: process.env.TANDEM_BASE_URL!, accessToken: await tokenFor(request) });
  const live = await tandem.projects.time(projectId, { from: START, to: END });
  const pinned = await tandem.measurements.create({ projectId, from: START, to: END, expectedRevision: live.revision, idempotencyKey: `submission-${id}` });
  return Response.json({ measurement: pinned.id, seconds: pinned.total_seconds });
}
```

```python
# Flask, with no SDK: three HTTP calls
import requests
H = {"Authorization": f"Bearer {token}"}
me = requests.get(f"{BASE}/api/v1/me", headers=H).json()
live = requests.get(f"{BASE}/api/v1/projects/{pid}/time", params={"from": START, "to": END}, headers=H).json()
pinned = requests.post(f"{BASE}/api/v1/measurements", headers={**H, "Idempotency-Key": f"submission-{sid}"},
                       json={"project_id": pid, "from": START, "to": END, "expected_revision": live["revision"]}).json()
```

Receiving webhooks needs the raw body:

```js
const event = await webhooks.verify({ headers: req.headers, body: rawBody, secret: process.env.TANDEM_WEBHOOK_SECRET });
if (seen.has(event.id)) return res.status(200).end(); // a replay inside the window passes the signature check
```

## Reading a sample

The pinned total can be unavailable. Preserve a null `coverage.seconds_total` separately from a measured zero. Read the project, policy, revision and exact start and end together. The end is excluded. Device details describe what remains available at the time of the authorized read. Retention can remove older reports.

For new requests, compare `interval.credited_ms` after weighting and clipping. The coverage total `credited_ms_sampled` is rounded down once to produce `seconds_sampled`. Older requests retain the original seconds-based selection and tie break to keep the pin reproducible.

The seeded draw has selection `random`. A matching reason or finding can add a `risk` selection. When there is no such match, an additional interval with the largest credited duration may appear as `longest` to preserve the original sample. If it was already drawn, it stays `random`. Add `coverage.random`, `coverage.risk` and `coverage.longest` (zero on older servers) to get the sample size. None of the labels establishes fraud.

## Decide whether more evidence would help

Use the SDK’s `reviewDecision` with one fresh, authorized pin and disjoint intervals whose exact weighted milliseconds are known independently. Do not pass sampled durations as an estimate of unsampled time. Keep the existing random sample pinned. Count independent support across intervals before rounding. A routine sample, low coverage, and independent contradictory evidence are different observations. Private or missing evidence carries no adverse inference.

When the supported subtotal meets the requirement, finish without asking for anything else. Otherwise the helper can identify the shortest authorized interval with an independently documented contradiction that could close the gap alone. It never sends a request. If support is unknown, scope is mixed, or no one eligible interval suffices, abstain. Recheck access at disclosure. Measure mistaken escalations and reviewer minutes per correct resolution against independent decisions.

## Duplicate credit

Tandem counts a moment once per member: no two credited spans overlap, across all of a member's projects. A program must add
the rule Tandem cannot know, because it is the program that pays:

- Keep a record of each accepted measurement (member ID, project ID, exact range, policy and revision, and submission).
  Overlapping **submission dates** do not establish that time was claimed twice: two projects can share a calendar
  week while receiving distinct credited minutes. Do not automatically reject a second submission on that basis.
- Reject or resolve repeated allocation of the *same credited work* only under the program's declared eligibility
  rules, using comparable pinned measurements and authorized evidence. If those do not establish duplication, mark
  it unresolved rather than fraudulent. Do not reconstruct exact credited units from rounded display totals.
- Different programs do not see each other's claims. Tandem has no shared claim registry; this kit cannot establish
  whether a cross-program rule was violated.
- Never key on the handle or the project name. Key on `me.id` and, for who they are, `hackclub.subject`.

To check two allocations without reading a timeline, use the TypeScript SDK with the two original authorized measurement pins.

```ts
const bounds = await tandem.measurements.overlap(before, after, {
  allocated: { beforeMs: 900_000, afterMs: 600_000 },
})
```

Omit `allocated` for the full amounts. Both measurements must be current, final and supported for the same project, revision, policy, estimator, human-time metric, input digest and cutoff. `sharedMinMs` and `sharedMaxMs` bound possible repeated credit. `additionalMinMs` and `additionalMaxMs` bound the new allocation. A positive upper bound alone cannot establish duplication. Treat `unresolved` as insufficient evidence. Do not sum pairwise bounds for three or more claims.

The organizer example checks `ORGANIZER_HACKCLUB_SUBJECT` against the authorized identity before pinning. Supply it from the program's authenticated session. Never trust an identifier supplied on a submission form.

## Test environment

You can run the whole thing on your own computer with a throwaway PostgreSQL:

```sh
export DATABASE_URL=postgres://postgres:secret@localhost:5432/tandem_test
cargo run -p tandem-server -- migrate
cargo run -p tandem-server -- invite alice          # prints a one-time sign-in code
cargo run -p tandem-server -- serve                 # http://127.0.0.1:8080
```

Sign in at the address with the code, register your app under Developers with your callback, and pair a recorder
with `tandem pair CODE --server http://127.0.0.1:8080`, or post made-up events as the SDK contract test does
(`cd sdk/typescript && TANDEM_TEST_DATABASE_URL=... pnpm test:contract`). Use `http://localhost` redirect URIs and
webhook addresses only against a local server. A hosted one needs https.

## Short guide for an organizer

1. Decide which policy you accept. The server defaults to `strict-v5`. Check your policy allowlist before accepting V5. Older saved measurements can still name `strict-v1`, `strict-v2` or `strict-v4`.
2. Register an app. Ask for `profile:read identity:read projects:read time:read measurements:create evidence:read`.
3. Run the submission flow above. Store the pin and the evidence with the submission.
4. For disputes, file an evidence request on the pin and let the member decide.
5. Pay on the pinned figure, not on a number read later.

## What is not here yet

- A shared claim registry across programs.
- A reviewer account with its own sign-in. Reviewers read what your server stores.
- Published SDKs for Python or Go. The HTTP API is plain JSON and the OpenAPI document is the contract.
- Hack Club's own approval of a counting policy.
