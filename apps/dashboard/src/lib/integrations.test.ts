// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from 'vitest';
import { gapLine, lockLine, statusBadge } from './integrations.ts';

describe('source health wording', () => {
  it('shows unknown coverage as not reported, never as working', () => {
    expect(statusBadge('unknown')).toEqual({ label: 'Not reported', tone: 'is-quiet' });
    expect(statusBadge('ok').label).toBe('Working');
    expect(statusBadge('problem').tone).toBe('is-warn');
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
