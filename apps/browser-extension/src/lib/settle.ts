// Focus accounting for one tab. Pure: the background owns storage, clocks and messaging.
//
// A slice is the focused time since the last settled point, at most SLICE_MAX_MS, and only when the
// newest trusted interaction is inside the interaction window at the slice end. Older time beyond the
// cap is dropped, never queued. `settled` only moves forward, so a slice cannot be counted twice.

import { SLICE_MIN_MS, SLICE_MAX_MS, type ActivityRequest } from './contract';
import { buildSlice, interactionAge } from './slices';
import type { PageMatch } from './sites';

export interface TabRecord {
  /** Page instance reported by the probe. A change (navigation or reload) restarts accounting. */
  pageId: string | null;
  /** Focus time up to here has been sent or deliberately dropped. */
  settled: number;
  /** Start of the latest focus run. */
  focusFrom: number | null;
  /** End of the latest finished run. Null while the tab is focused. */
  focusTo: number | null;
  focusing: boolean;
}

export type TabRecords = Record<string, TabRecord>;

/** Applies the browser's focus state at `now`: only `focusedTabId` (active tab of the focused window) is focused. */
export function observeFocus(records: TabRecords, focusedTabId: number | null, now: number): void {
  for (const [key, record] of Object.entries(records)) {
    if (record.focusing && Number(key) !== focusedTabId) {
      record.focusing = false;
      record.focusTo = now;
    }
  }
  if (focusedTabId === null) return;
  const key = String(focusedTabId);
  const record = records[key];
  if (!record) {
    records[key] = { pageId: null, settled: now, focusFrom: now, focusTo: null, focusing: true };
  } else if (!record.focusing) {
    record.focusing = true;
    record.focusFrom = now;
    record.focusTo = null;
  }
}

/** Ends a focus run that the probe reports as no longer focused or visible. */
export function endFocus(record: TabRecord, now: number): void {
  if (!record.focusing) return;
  record.focusing = false;
  record.focusTo = now;
}

/** Starts accounting for a new page instance in this tab. Time before now is not counted. */
export function resetForPage(record: TabRecord, pageId: string, now: number): void {
  if (record.pageId === pageId) return;
  record.pageId = pageId;
  record.settled = now;
}

/** Produces at most one slice for the focus time since the last settled point, then advances `settled`. */
export function settleSlice(
  record: TabRecord,
  now: number,
  lastInteraction: number | null | undefined,
  match: PageMatch,
): ActivityRequest | null {
  if (!record.focusing && record.focusTo === null) return null;
  const end = record.focusing ? now : (record.focusTo as number);
  const start = Math.max(record.settled, record.focusFrom ?? end);
  if (end > record.settled) record.settled = end;
  const span = end - start;
  if (span < SLICE_MIN_MS) return null;
  const ms = Math.min(span, SLICE_MAX_MS);
  const slice = buildSlice(match, ms, interactionAge(end, lastInteraction));
  return slice && { ...slice, end_ms: end };
}

/** Only a window confirmed as a normal (non-private) window may be counted. Unknown counts as private. */
export function isCountableWindow(win: { incognito?: boolean } | undefined): boolean {
  return win?.incognito === false;
}

/**
 * Why a produced slice must not be sent. Focus is not checked here: the slice already describes focused
 * time, and the probe's current focus is judged when the slice is built.
 */
export type SendBlock = 'not_matched' | 'paused';
/** Everything the popup can explain about a tab that is not counted. */
export type LocalReason = SendBlock | 'incognito' | 'not_focused' | 'no_interaction' | 'recorder_unavailable';

export function sendBlock(input: { match: PageMatch | null; paused: boolean }): SendBlock | null {
  if (!input.match) return 'not_matched';
  if (input.paused) return 'paused';
  return null;
}
