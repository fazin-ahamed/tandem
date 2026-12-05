// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from 'vitest';
import { gapLine, lockLine, sourceLines, statusBadge, type Source } from './integrations.ts';

describe('source health wording', () => {
  it('shows unknown coverage as unknown, never as working', () => {
    expect(statusBadge('unknown')).toEqual({ label: 'Unknown', tone: 'is-quiet' });
    expect(statusBadge('ok').label).toBe('Working');
    expect(statusBadge('problem').tone).toBe('is-warn');
  });

  it('distinguishes stale coverage from a current report', () => {
    const source: Source = {
      source_id: 'recorder', last_reported_at: '', status: 'unknown', coverage_reported: true, coverage_conflicted: false,
      screen_lock: null, problems: [],
      provenance: { observer_root: null, transports: [], contains_unverified: true, independence: 'unknown' },
      capability_report: { capabilities: ['screen_lock'], source_version: '1', reported_at: '', received_at: '', state: 'stale' },
    };
    expect(sourceLines(source)).toContain('Coverage report is over 24 hours old. Current coverage is unknown.');
  });

  it('says what an unconfirmed or unreadable lock means for locked time', () => {
    expect(lockLine(null)).toBe('Screen lock: no report kept');
    expect(lockLine({ state: 'unconfirmed', at: '', gap_seconds: null })).toMatch(/locked time may count/);
    expect(lockLine({ state: 'unavailable', at: '', gap_seconds: 180 })).toMatch(/for 3m/);
    expect(lockLine({ state: 'working', at: '', gap_seconds: null })).toMatch(/detected/);
  });

  it('says what each dropped stretch covered', () => {
    expect(gapLine({ at: '', code: 'dropped-age', gap_seconds: 120 })).toBe('Events too old to send were dropped covering 2m');
    expect(gapLine({ at: '', code: 'dropped-size', gap_seconds: null })).toBe('Events over the size limit were dropped');
  });
});
