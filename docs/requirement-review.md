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
