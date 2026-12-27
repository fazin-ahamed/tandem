# Check one direct-time requirement

Use an authorized, final measurement and declare the requirement once. A program with evidence access can ask the owner for one answer without requesting the activity timeline.

```ts
const request = await tandem.evidence.requests.create(pin.measurementId, {
  purpose: 'verification',
  requestKey: stableKey,
  requiredDirectMs: 3_600_000,
})
// After the owner approves, use the original project, measurement and revision.
const answer = await tandem.evidence.requests.answer({ ...pin, requestId: request.id }, 3_600_000)
```

The API shape is `extra: ["answer"]` and `required_direct_ms` in whole milliseconds. Keep the same key and question for retries. The request is restricted to the original OAuth grant and project. This permission exposes no sample, findings, device list or intervals. Existing measurement access remains unchanged. A second question on an overlapping project period under that grant is refused while the pin lives, even after a decline or expiry of the approval.

“Established” means the frozen policy classified enough time as direct with supported coverage and no pending activity at pinning. Weighted milliseconds are summed before rounding. This is a statement about that ledger. It cannot establish human attention, effort or intent. Never treat refusal, low coverage, an unavailable grant or “unresolved” as misconduct. Keep ordinary sampling separate from the evidence used for the decision. The private recovery trial is excluded.

## Scoped support pilot

The server defaults to the existing coverage rule. An isolated test service can set `TANDEM_SCOPED_REVIEW_PILOT=true` before starting the server. New measurements then freeze supported direct milliseconds in the transaction that creates the pin. Support requires an observed human interval and matching project focus on the same device, source and boot. It ends at interruptions or after 60 seconds without renewed focus. Conflicting and expired spans are excluded. Missing required evidence leaves the answer unresolved. The ledger and earlier pins stay unchanged.

Ordinary grants and web sessions start at the requested boundary. To check continuity across that boundary, an app needs fresh approval for `evidence:continuity` alongside `time:read`, `measurements:create` and `evidence:read`. The server can then examine up to 60 seconds before the start to establish support for existing credit inside the window. Earlier time adds nothing. This permission discloses no preceding events to the app. Reading the answer still requires the owner's separate approval. See the [boundary tests and limits](../research/reviewer-gauntlet/review-continuity.md).

Under the pilot, direct support in a limited project can establish the requirement when the scoped subtotal suffices. A project-wide warning by itself cannot answer the question. An approved answer shares only the decision for that fixed question. Interval sampling is a different permission. Its `sampling_basis` is pinned on request creation. `credited_ms_v1` samples cumulative credited milliseconds and discloses each selected row at most once. `rows_v1` retains the existing row selection.
