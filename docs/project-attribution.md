# Project attribution corrections

A member can say that time Tandem counted for one project belongs to another of their projects. This is a
correction of where time sits, never of how much there is.

## How it works

- The engine counts first. The correction is applied to the finished ledger, when a revision is published, so it
  cannot change a total: credit inside the range that one project holds is handed to the other, and nothing else is
  touched. A span that crosses an edge of the range is cut there.
- Every route to a revision applies the active corrections the same way (full recompute, checkpoint resume,
  retention carry-forward), so a recount never loses one.
- No moment is credited twice: the ledger's own overlap checks run after the correction, and a property test applies
  random corrections to random ledgers and checks both the total and the absence of overlap.
- Official accounting is untouched. The engine, the policy and the hours it counts are the same. The member is only
  choosing the project label for time that already counted.

## What is refused

| Code | When |
| --- | --- |
| `pinned` | A live measurement (a figure a program pinned) covers either project in the range. Applies to making and to undoing a correction. |
| `overlap` | An active correction already covers part of that range for either project. Undo it first. This also stops a correction being applied twice or chained into a loop. |
| `too_old` | The range starts before the history Tandem keeps in detail. |
| `move_limit` | 200 corrections are already in force. |
| 404 | Either project is not the caller's. Another member's project looks like no project. |
| 403 | Not a signed-in member on the web. Devices and apps cannot make corrections. |

Ranges are at most a year. A reason (200 characters) is optional.

## Audit

Rows are never deleted. `attribution_moves` keeps who (the owner), what, when, the reason, how much it carried
(`moved_ms`, under the published policy, as a record), and `undone_at` when it was reversed. The list is in the
account export. Undoing a correction restores every millisecond.

## API

- `POST /api/v1/attribution-moves` with `from_project`, `to_project`, `from`, `to`, optional `reason` and
  `dry_run`. A dry run stores nothing and answers what would move.
- `GET /api/v1/attribution-moves`
- `POST /api/v1/attribution-moves/{id}/undo`

The dashboard puts this under a project's Manage tab: pick the destination and the range, check what moves, then
confirm. The confirmation is disabled until a preview of exactly that range has been read.

## Known limits

- The correction moves credited time. It does not edit the events, so the evidence view of a project still lists the
  events under the project that recorded them.
- Weighted spans (shadow policies) cut at an edge can differ by under a millisecond from the uncut span, because
  weights round per span. Official spans carry full weight and cut exactly.
