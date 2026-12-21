// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from 'vitest';
import { counts, groupByDay, keyOf, kind, pickVisibleSession, sessionActivity } from './session-list.ts';
import type { Session } from './timeline.ts';

const s = (start: number, counted: number, withAgent = 0, alone = 0): Session => ({ project: 'p', start, end: start + 1, counted, withAgent, alone });

describe('session list', () => {
  it('says who was working', () => {
    expect(kind(s(0, 600))).toBe('you');
    expect(kind(s(0, 600, 300))).toBe('agent');
    expect(kind(s(0, 600, 0, 120))).toBe('agent');
    expect(kind(s(0, 0, 0, 900))).toBe('alone');
  });

  it('groups by day, newest first, keeps each day total whatever the filter, and drops empty days', () => {
    const mon = new Date(2026, 11, 14);
    const tue = new Date(2026, 11, 15);
    const groups = groupByDay(
      [
        { date: mon, sessions: [s(1, 600), s(5, 300, 300)] },
        { date: tue, sessions: [s(9, 0, 0, 900)] },
      ],
      'you',
    );
    expect(groups).toHaveLength(1);
    expect(groups[0].date).toBe(mon);
    expect(groups[0].counted).toBe(900);
    expect(groups[0].sessions.map((x) => x.start)).toEqual([1]);
    expect(groupByDay([{ date: mon, sessions: [s(1, 600), s(5, 300)] }, { date: tue, sessions: [s(9, 60)] }]).map((g) => g.date)).toEqual([tue, mon]);
  });

  it('drops the selected detail when filters hide its sitting', () => {
    const date = new Date(2026, 11, 14);
    const mixed = s(4, 600, 0, 300);
    const solo = s(10, 600);
    const days = [{ date, sessions: [mixed, solo] }];
    expect(pickVisibleSession(groupByDay(days), keyOf(mixed))).toBe(mixed);
    expect(pickVisibleSession(groupByDay(days, 'you'), keyOf(mixed))).toBe(solo);
    expect(pickVisibleSession(groupByDay(days, 'alone'), keyOf(mixed))).toBeNull();
  });

  it('does not call sequential human and agent time work done together', () => {
    expect(sessionActivity(s(0, 600, 0, 300))).toBe('You and separate agent activity');
    expect(sessionActivity(s(0, 600, 300))).toBe('Human and agent activity overlapped');
    expect(sessionActivity(s(0, 0, 0, 300))).toBe('Only agent activity observed');
    expect(sessionActivity(s(0, 600))).toBe('Your activity');
  });

  it('counts each kind', () => {
    expect(counts([s(0, 60), s(1, 60, 30), s(2, 0, 0, 60), s(3, 60)])).toEqual({ all: 4, agent: 1, you: 2, alone: 1 });
  });
});
