// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from 'vitest';
import { deviceState } from './devices.ts';

const now = Date.parse('2026-12-09T12:00:00Z');
const health = (last_reported_at: string | null, ...statuses: string[]) => ({
  id: 'a', label: 'a', kind: 'computer', os: null, last_reported_at,
  sources: statuses.map((status) => ({ status }) as never),
});

describe('device state', () => {
  it('never claims more than what was received', () => {
    expect(deviceState(undefined, now).label).toBe('Nothing received yet');
    expect(deviceState(health(null), now).label).toBe('Nothing received yet');
    expect(deviceState(health('2026-12-09T11:55:00Z', 'unknown'), now).label).toBe('Heard from just now');
    expect(deviceState(health('2026-12-08T11:55:00Z'), now).label).toBe('Quiet or offline');
    expect(deviceState(health('2026-12-09T11:55:00Z', 'ok', 'problem'), now).label).toBe('Needs attention');
  });
});
