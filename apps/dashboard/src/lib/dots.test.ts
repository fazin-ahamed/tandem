// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from 'vitest';
import { DOTS, dotColumn, dotUnit } from './dots.ts';
import { duration, shortDuration, spokenDuration } from './format.ts';
import { edgeParam, weekEdges } from './week.ts';

const kinds = (column: string[]) => ['is-you', 'is-tandem', 'is-solo'].map((k) => column.filter((c) => c === k).length);

describe('the dot chart', () => {
  it('picks the smallest unit that fits the longest day into 30 dots', () => {
    expect(dotUnit([{ counted: 25 * 60, withAgent: 0, alone: 0 }])).toBe(1);
    expect(dotUnit([{ counted: 4 * 3600, withAgent: 0, alone: 3600 }])).toBe(10);
    expect(dotUnit([{ counted: 40 * 3600, withAgent: 0, alone: 0 }])).toBe(80);
    expect(dotUnit([])).toBe(1);
  });

  it('stacks your time, then time with the agent, then the agent alone', () => {
    const column = dotColumn({ counted: 7200, withAgent: 3600, alone: 1800 }, 10);
    expect(column).toHaveLength(DOTS);
    expect(kinds(column)).toEqual([6, 6, 3]);
    expect(column.indexOf('is-tandem')).toBe(6);
  });

  it('never hides a little time, and never double counts agent overlap', () => {
    expect(kinds(dotColumn({ counted: 30, withAgent: 30, alone: 20 }, 10))).toEqual([0, 1, 1]);
    expect(kinds(dotColumn({ counted: 600, withAgent: 0, alone: 0 }, 10))).toEqual([1, 0, 0]);
  });
});

describe('writing time', () => {
  it('formats durations the same way everywhere', () => {
    expect([duration(0), duration(59), duration(61), duration(3720)]).toEqual(['0s', '59s', '1m', '1h 2m']);
    expect([shortDuration(0), shortDuration(20), shortDuration(3900)]).toEqual(['', '<1m', '1h05']);
    expect(spokenDuration(3660)).toBe('1 hour, 1 minute');
  });

  it('runs the week from a local Monday', () => {
    const edges = weekEdges(1, new Date(2026, 10, 30, 15));
    expect(edges.map((d) => d.getDate())).toEqual([23, 24, 25, 26, 27, 28, 29, 30]);
    expect(edges.every((d) => d.getHours() === 0)).toBe(true);
    expect(edgeParam(edges).split(',')).toHaveLength(8);
  });
});
