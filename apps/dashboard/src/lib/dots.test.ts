// SPDX-License-Identifier: AGPL-3.0-only
import { expect, test } from 'vitest';
import { level, pond, ribbon, stretches, wake, shadowed, type Shade } from './dots.ts';

const lanes = { top: 10, thick: 46, overlap: 22 };
const draw = (you: [number, number][], agent: [number, number][]) => {
  const day: [number, number] = [0, 1000];
  const of = (all: [number, number][]) => stretches(all.map(([start, end]) => ({ start, end })), day, 1000);
  return ribbon(of(you), of(agent), lanes, 1000, 90, 8);
};
const between = (dots: ReturnType<typeof draw>, shade: Shade) => {
  const x = dots.filter((d) => d.shade === shade).map((d) => d.x);
  return x.length ? [Math.min(...x), Math.max(...x)] : null;
};

test('dots stay within the time they stand for', () => {
  const dots = draw([[100, 400]], [[300, 700]]);
  for (const [shade, from, to] of [['you', 100, 400], ['with', 300, 400], ['alone', 300, 700]] as const) {
    const [first, last] = between(dots, shade)!;
    expect(first).toBeGreaterThanOrEqual(from - 4);
    expect(first).toBeLessThan(from + 12);
    expect(last).toBeLessThanOrEqual(to + 4);
    expect(last).toBeGreaterThan(to - 24);
  }
});

test('a moment shorter than a dot still shows', () => {
  expect(between(draw([[501, 503]], []), 'you')).not.toBeNull();
  expect(between(draw([], [[501, 503]]), 'alone')).not.toBeNull();
});

test('orange only appears where both were there', () => {
  expect(between(draw([[100, 200]], [[300, 400]]), 'with')).toBeNull();
});

test('the stream stands at each day’s own height and never above the higher of two days', () => {
  const values = [3, 0, 5, 5, 1];
  values.forEach((value, i) => expect(level(values, i)).toBe(value));
  for (let at = -0.5; at <= 4.5; at += 0.05) {
    const near = [values[Math.max(0, Math.floor(at))], values[Math.min(4, Math.max(0, Math.ceil(at)))]];
    expect(level(values, at)).toBeGreaterThanOrEqual(Math.min(...near));
    expect(level(values, at)).toBeLessThanOrEqual(Math.max(...near));
  }
});

test('counted time lies above the line and the agent’s own below it', () => {
  const dots = wake([{ you: 1, with: 1, alone: 2 }, { you: 1, with: 1, alone: 2 }], 400, 230, 8);
  const y = (shade: Shade) => dots.filter((d) => d.shade === shade).map((d) => d.y);
  expect(Math.max(...y('you'))).toBeLessThan(Math.max(...y('with')));
  expect(Math.max(...y('with'))).toBeLessThan(Math.max(...y('alone')));
  // As much water above the line as below, so as many dots, give or take a row.
  expect(Math.abs(y('you').length + y('with').length - y('alone').length)).toBeLessThan(110);
  expect(wake([{ you: 0, with: 0, alone: 0 }], 400, 230, 8).every((d) => d.shade === 'water')).toBe(true);
});

test('a pond is orange up to the shared part', () => {
  const part = (shared: number) => { const all = pond(0.8, shared, 200, 160, 8); return all.filter((d) => d.shade === 'with').length / all.length; };
  expect(part(0)).toBe(0);
  expect(part(1)).toBe(1);
  expect(part(0.5)).toBeCloseTo(0.5, 0);
});

test('leaves a shadow where a stream was filtered away', () => {
  const lanes = { top: 4, thick: 20, overlap: 8 };
  const draw = (you: { from: number; to: number }[]) => ribbon(you, [], lanes, 200, 40, 8);
  const all = draw([{ from: 0, to: 60 }, { from: 120, to: 180 }]);
  const seen = shadowed(all, draw([{ from: 0, to: 60 }]));
  expect(seen).toHaveLength(all.length);
  expect(seen.some((d) => d.shade === 'faint' && d.x > 110)).toBe(true);
  expect(seen.every((d) => (d.x < 70 ? d.shade !== 'faint' : d.shade !== 'you'))).toBe(true);
});
