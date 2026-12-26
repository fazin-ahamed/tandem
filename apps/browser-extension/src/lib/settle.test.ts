import { describe, expect, it } from 'vitest';
import { endFocus, isCountableWindow, observeFocus, resetForPage, sendBlock, settleSlice, type TabRecord, type TabRecords } from './settle';
import type { PageMatch } from './sites';

const preview: PageMatch = { kind: 'preview', port: 5173 };
const T = 1_000_000;

function fresh(records: TabRecords, tabId: number, now: number): TabRecord {
  observeFocus(records, tabId, now);
  return records[String(tabId)] as TabRecord;
}

describe('focus accounting', () => {
  it('sends one 15 s slice for 15 s of focus with recent input', () => {
    const records: TabRecords = {};
    const record = fresh(records, 1, T);
    resetForPage(record, 'page-a', T);
    const slice = settleSlice(record, T + 15_000, T + 14_000, preview);
    expect(slice).toEqual({ v: 1, type: 'activity', kind: 'preview', port: 5173, ms: 15_000, interaction_age_ms: 1_000, end_ms: T + 15_000 });
  });

  it('never sends for a tab that is not the focused tab (left open in the background)', () => {
    const records: TabRecords = {};
    observeFocus(records, 2, T);
    const background = records['1'];
    expect(background).toBeUndefined();
    const record: TabRecord = { pageId: 'p', settled: T, focusFrom: null, focusTo: null, focusing: false };
    expect(settleSlice(record, T + 60_000, T + 59_000, preview)).toBeNull();
  });

  it('counts only the focused part of a run that ended, and not after it', () => {
    const record: TabRecord = { pageId: 'p', settled: T, focusFrom: T, focusTo: T + 6_000, focusing: false };
    expect(settleSlice(record, T + 30_000, T + 5_500, preview)?.ms).toBe(6_000);
    expect(settleSlice(record, T + 45_000, T + 5_500, preview)).toBeNull();
  });

  it('drops focus time older than the slice cap instead of queueing it', () => {
    const record: TabRecord = { pageId: 'p', settled: T, focusFrom: T, focusTo: null, focusing: true };
    expect(settleSlice(record, T + 40_000, T + 39_000, preview)?.ms).toBe(15_000);
    expect(settleSlice(record, T + 40_000, T + 39_000, preview)).toBeNull();
  });

  it('does not double count: a settled point only moves forward', () => {
    const record: TabRecord = { pageId: 'p', settled: T, focusFrom: T, focusTo: null, focusing: true };
    expect(settleSlice(record, T + 15_000, T + 14_000, preview)?.ms).toBe(15_000);
    expect(settleSlice(record, T + 15_000, T + 14_000, preview)).toBeNull();
    expect(settleSlice(record, T + 20_000, T + 19_000, preview)?.ms).toBe(5_000);
  });

  it('sends nothing for stale input, even while focused', () => {
    const record: TabRecord = { pageId: 'p', settled: T, focusFrom: T, focusTo: null, focusing: true };
    expect(settleSlice(record, T + 15_000, T - 61_000, preview)).toBeNull();
    expect(settleSlice(record, T + 15_000, null, preview)).toBeNull();
  });

  it('a page change restarts accounting so time on the old page is not counted', () => {
    const record: TabRecord = { pageId: 'old', settled: T, focusFrom: T, focusTo: null, focusing: true };
    resetForPage(record, 'new', T + 10_000);
    expect(settleSlice(record, T + 15_000, T + 14_000, preview)?.ms).toBe(5_000);
  });

  it('a focus change ends the run in the probe, and the tail is settled by the next report', () => {
    const records: TabRecords = {};
    const record = fresh(records, 1, T);
    resetForPage(record, 'a', T);
    observeFocus(records, 2, T + 4_000);
    expect(record.focusing).toBe(false);
    expect(settleSlice(record, T + 9_000, T + 2_000, preview)?.ms).toBe(4_000);
  });

  it('endFocus from a probe report ends the run at that moment', () => {
    const record: TabRecord = { pageId: 'p', settled: T, focusFrom: T, focusTo: null, focusing: true };
    endFocus(record, T + 3_000);
    expect(settleSlice(record, T + 9_000, T + 2_000, preview)?.ms).toBe(3_000);
  });
});

describe('send gate', () => {
  it('counts only confirmed normal windows: private and unknown windows never count', () => {
    expect(isCountableWindow({ incognito: false })).toBe(true);
    expect(isCountableWindow({ incognito: true })).toBe(false);
    expect(isCountableWindow({})).toBe(false);
    expect(isCountableWindow(undefined)).toBe(false);
  });

  it('never sends for an unmatched page or while paused', () => {
    expect(sendBlock({ match: null, paused: false })).toBe('not_matched');
    expect(sendBlock({ match: preview, paused: true })).toBe('paused');
    expect(sendBlock({ match: preview, paused: false })).toBeNull();
  });
});
