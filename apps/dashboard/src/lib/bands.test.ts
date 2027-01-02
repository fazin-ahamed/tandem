// SPDX-License-Identifier: AGPL-3.0-only
import { expect, test } from 'vitest';
import { busy, smooth, soften } from './bands.ts';
import type { Segment } from './timeline.ts';

const piece = (start_ms: number, end_ms: number, kind: Segment['kind'], project_id = 'a') => ({ start_ms, end_ms, kind, project_id, counted_ms: end_ms - start_ms }) as Segment;

test('the line stands at each day’s own height and never passes the higher or lower of two days', () => {
  const values = [3, 0, 5, 5, 1, 2, 9];
  const line = smooth(values);
  values.forEach((value, i) => expect(line(i + 0.5)).toBeCloseTo(value, 10));
  for (let at = 0; at <= 7; at += 0.05) {
    const near = [values[Math.max(0, Math.floor(at - 0.5))], values[Math.min(6, Math.max(0, Math.ceil(at - 0.5)))]];
    expect(line(at)).toBeGreaterThanOrEqual(Math.min(...near) - 1e-9);
    expect(line(at)).toBeLessThanOrEqual(Math.max(...near) + 1e-9);
  }
  expect(smooth([])(1)).toBe(0);
  expect(smooth([4])(0.2)).toBe(4);
});

test('each part of the clock holds how much of it was busy', () => {
  const parts = busy([piece(0, 100, 'you'), piece(100, 175, 'with_agent'), piece(300, 400, 'agent_alone')], [0, 400], 4);
  expect(parts).toEqual([{ you: 1, with: 0, alone: 0 }, { you: 0, with: 0.75, alone: 0 }, { you: 0, with: 0, alone: 0 }, { you: 0, with: 0, alone: 1 }]);
});

test('projects at the same time count once, and orange is where both were there', () => {
  const parts = busy([piece(0, 100, 'you'), piece(0, 100, 'you', 'b'), piece(50, 100, 'agent_alone', 'c')], [0, 100], 2);
  expect(parts).toEqual([{ you: 1, with: 0, alone: 0 }, { you: 0, with: 1, alone: 0 }]);
});

test('a short moment still shows, and nothing outside the clock is drawn', () => {
  expect(busy([piece(501, 502, 'you')], [0, 1000], 10)[5].you).toBeGreaterThan(0.1);
  expect(busy([piece(-50, -10, 'you'), piece(1000, 1200, 'you')], [0, 1000], 10).every((band) => !band.you)).toBe(true);
  expect(busy([piece(0, 1, 'you')], [5, 5], 3)).toHaveLength(3);
});

test('softening keeps a long stretch full and adds nothing', () => {
  const soft = soften(busy([piece(300, 700, 'you')], [0, 1000], 100));
  const sum = (from: number, to: number) => soft.slice(from, to).reduce((total, band) => total + band.you, 0);
  expect(soft[50].you).toBeCloseTo(1, 5);
  expect(soft[30].you).toBeGreaterThan(0.4);
  expect(sum(0, 20) + sum(80, 100)).toBe(0);
  expect(sum(0, 100)).toBeCloseTo(40, 5);
  expect(soft.every((band) => band.with === 0 && band.alone === 0)).toBe(true);
});
