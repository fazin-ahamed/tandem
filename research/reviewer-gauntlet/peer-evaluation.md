# What a fair comparison can establish

The official [Kairos project documentation](https://kairos.hackclub.com/docs) describes focus categories, separate agent time, per-project totals, and a trust signal. [Hindsight’s pinned review documentation](https://github.com/hackclub/Hindsight/blob/11636920755bd60579ec8dc66a157e62998b97fa/docs/content/privacy/reviews.mdx) documents scoped time and timeline permissions, attention check-ins, reviewer access logging, and the ability to freeze and read signed claims. It already exposes useful rework and steering observations. The reviewed [Kairos trust code](https://github.com/hackclub/kairos/blob/b8a03c28d89c1527255b03f11fbc5474c14a3d7a/crates/server/src/api/read.rs#L271-L282) serializes a trust category, not measured classifier accuracy. Both offer different observations and tradeoffs. A missing public description is not proof another implementation lacks a feature. No live competitor endpoint, real participant, or reviewer was tested here.

Freeze examples and expected outcomes before exposing them to reviewers. Compare each tracker only on what its supported, permitted agent harnesses actually observe. Where one has added attention or owner input, run a second condition that supplies the same evidence to every system that supports it. Do not count unsupported outputs as correct zero or hide them from the denominator.

| Fixture | Correct reviewer conclusion |
| --- | --- |
| Two background agents on two genuine projects overlap | Regular work pattern. No automatic hold, penalty, or fraud indication from overlap. |
| A person steers a change while two agents run | Show the actual decision if verified. Do not turn tool runtime or overlapping prompts into extra human minutes. |
| Person quietly reads versus person away; observation is identical | If no source distinguishes the worlds, both must remain unknown. |
| Same scoped pin is redelivered or retried | No double credit. Compare exact receipt identity, not date or duration alone. |
| Same project and date, but a different metric epoch or policy digest | Numbers aren't directly comparable. Don't infer deterioration or misconduct. |
| Prior pin lost current authorization or expired | No comparison, no substitute zero, no leak or retained result via a cache. |
| A failed test and a successful process close coexist | Show both facts; neither is proof of a person's contribution or lack of work. |
| Replay with checked correction on the same metric and window | Show the difference in the two pinned figures. Do not claim what caused the delta without separate evidence. |

For the pilot, counterbalance the review order, measure time to the first correct answer and error rates rather than click count, freeze scoring before analysis, and include randomly selected unflagged claims. Pair outcomes by fixture and report sample size, missing outputs, intervals or paired spread. A confidence interval must not replace an explicit account of a fixture the tool could not support. Do not publish a speed or fraud-reduction claim without matched observations and repeatable supporting evidence.

## How to try Tandem’s new comparison

The draft SDK method is `tandem.measurements.compare(earlierPin, laterPin)`. Each pin supplies the expected measurement, project and revision. The method uses two fresh reads under one unchanged OAuth token and the existing read permission. It returns a signed difference of the pinned millisecond figures, a separate difference between rounded display values, and says if coverage is limited. It returns no change when the scopes or measurement definitions differ or a safe comparison cannot be made. Neither read loads findings or source evidence. No browser data, participant data, credit decisions, or automatic cases are involved.

After building the SDK, an authorized reviewer can run [the read-only example](../../sdk/typescript/examples/compare-measurements.mjs) with their existing grant. A token change aborts the comparison; successful independent reads are not an atomic authorization snapshot. Results reflect what each request could see at read time, not permanent access. Current rights are checked again on a fresh comparison. No SDK or hosted feature release is implied by changes in this draft.

## Technical verification in this round

- [Parallel projects](../../docs/parallel-projects.md): source and runtime receipts are scoped to their explicit project. The versioned synthetic fixture preserves 10 distinct human minutes across both projects, and separate agent work. It adds no finding for ordinary concurrency. The tests keep equal-strength overlapping human claims and blob replay controls separate from normal agent parallelism. Old pins are not rewritten.
- [Recount write migration](../../migrations/0031_ingest_queue_write.sql): the new draft schedules the recalculation in the same authenticated event-write transaction and one database round trip for that write stage. Earlier builds sent two calls for a write with notifications disabled and three when notifying. The evidence trigger still finishes before touching the queue. The direct local PostgreSQL fixture checks deadline preservation, rollback, idempotence and stale worker behavior. This is not an observed end-to-end speedup, and a deployment would need to migrate before starting this binary.
- The SDK compare reads both precise archived windows using the original auth rules. There are no new public work traces and no auto-flagging. The conformance tests include a millisecond mismatch hidden by old display strings, incompatible policy/estimator, expired/withheld data, wrong pin, caller change during retries, and rounded display vs. exact-time differences.
