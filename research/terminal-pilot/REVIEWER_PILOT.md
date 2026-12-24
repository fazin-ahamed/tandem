# Tandem reviewer rehearsal

This is a **synthetic local pilot**, not an organizer integration and not a score or a fraud detector. One person can rehearse both roles; that is not independent human validation. No calls to APIs, files, exports, real accounts, programs or telemetry occur. The source models a trusted monotonic clock, trusted aliases and a preclassified claim discrepancy. Those are fixture assumptions, not authentication or a test of the classifier.

## Try it

Requires Node 20+:
```sh
node reviewer-dry-run.cjs --demo
node --test reviewer-dry-run.test.cjs
```

1. **Builder:** check the named recipient, revision, exact fields, review window, expiry, and revocation warning. Try declining; no reviewer copy should be shown. Rerun to grant just the displayed data.
2. **Reviewer:** identify the time ranges actually disputed. Are the in-between minutes affected? How many *official* minutes would you deduct? Choose `cannot_determine`, `note_discrepancy` or `close_without_action`. Those are rehearsal notes, not payout actions. The CLI never asks for private text.
3. **Builder:** explain whether revoking a grant could erase information a reviewer already copied.

The example has [1,7) and [10,14) seconds relative to the pinned claim. The 3-second gap is not disputed. The total width is 10 seconds, but the pinned official credit for the whole claim is only 2 seconds. The evidence does not say how much of those 2 seconds corresponds to the disputed intervals. The correct answer is **unknown**, not 0, 2, 10, or minus 8 seconds. A declined signal and missing coverage are not evidence of dishonesty. Revocation blocks new reads and cannot erase an external copy.

## Facilitating a real, consented usability check later

No one has been contacted. An organizer reviewer should not be recruited or shown any member's data without authorization. Start with fictional cases, allow opting out at any time, and separately agree what task timings and answers may be saved. No participant names or accounts needed in the study log.

- Predeclare tasks: identify the correct revision, list all disputed windows but no gaps, distinguish interval duration from credited minutes, identify the appropriate next step, and explain the revocation limit. No follow-up hints on first attempt. A critical misunderstanding is any proposed automatic ban or deduction from these observations.
- Compare the current conventional notice list against a grouped packet with *exactly the same underlying observations*. Match case difficulty and labels. Randomize order; don't let a participant repeat the identical case and learn the answer. Blind independent judges to the assigned interface and allow `cannot determine`.
- Count correct decisions, wrongly withheld legitimate minutes, abstentions, and active handling time incl re-open/appeal. Report all denominators, all missing tasks, per-person results where disclosure is unnecessary, and median with uncertainty. With a small pilot, publish usability findings instead of performance percentages.
- Stay private/shadow until both roles understand the disclosure and uncertainty, there are no unauthorized field exposures or case-crossing reads, and the new UI does not increase wrongful holds. Benchmark helpers and scripted decisions are not human subjects or payer approval.

## Production boundary

The existing organizer kit requires an authenticated per-member program grant and explicit approval for additional evidence. Use that authorization in production, not the integer aliases or in-memory ticket in this rehearsal. An organizer normally stores a copy under its own policy; a private member grant cannot erase that copy. Any further real rollout needs retention/deletion handling, accessibility, native harness validation, and double-blind field testing. Keep experimental evidence separate from the official program API.
