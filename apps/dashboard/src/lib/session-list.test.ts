// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from 'vitest';
import { counts, isLit, kind, sessionActivity } from './session-list.ts';
import type { Session } from './timeline.ts';

const s = (start: number, counted: number, withAgent = 0, alone = 0): Session => ({ project: 'p', start, end: start + 1, counted, withAgent, alone });

describe('session list', () => {
  it('says who was working', () => {
    expect(kind(s(0, 600))).toBe('you');
    expect(kind(s(0, 600, 300))).toBe('agent');
    expect(kind(s(0, 600, 0, 120))).toBe('you');
    expect(kind(s(0, 0, 0, 900))).toBe('alone');
  });

  it('lights what matches both the kind and the project', () => {
    const tandem = s(4, 600, 300);
    expect(isLit(tandem, 'all', 'all')).toBe(true);
    expect(isLit(tandem, 'agent', 'p')).toBe(true);
    expect(isLit(tandem, 'agent', 'other')).toBe(false);
    expect(isLit(tandem, 'you', 'all')).toBe(false);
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
