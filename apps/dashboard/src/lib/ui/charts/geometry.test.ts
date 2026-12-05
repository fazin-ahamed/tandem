// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from 'vitest';
import { columnRects, heatLevel, niceMax, trendPaths } from './geometry.ts';

const box = { width: 200, height: 100, left: 10, right: 10, top: 10, bottom: 10 };

describe('niceMax', () => {
  it('rounds up to a round number', () => {
    expect(niceMax(0.7)).toBe(1);
    expect(niceMax(7)).toBe(10);
    expect(niceMax(21)).toBe(25);
    expect(niceMax(48)).toBe(50);
    expect(niceMax(100)).toBe(100);
  });

  it('never returns zero or a non-number', () => {
    expect(niceMax(0)).toBe(1);
    expect(niceMax(Number.NaN)).toBe(1);
    expect(niceMax(-4)).toBe(1);
  });
});

describe('trendPaths', () => {
  it('places the largest value at the top and a zero on the baseline', () => {
    const { points } = trendPaths([0, 10], box, 10);
    expect(points[0]).toEqual([10, 90]);
    expect(points[1]).toEqual([190, 10]);
  });

  it('centres a single point and does not divide by zero', () => {
    const { points, line, area } = trendPaths([5], box, 10);
    expect(points).toHaveLength(1);
    expect(points[0]![0]).toBe(100);
    expect(line).toBe('');
    expect(area).toBe('');
  });

  it('draws one cubic curve that starts and ends on the points and closes the fill on the baseline', () => {
    const { line, area } = trendPaths([2, 8, 4], box, 10);
    expect(line).toBe('M10,74C40,58 70,26 100,26C130,26 160,47.33 190,58');
    expect(area).toBe(`${line}L190,90L10,90Z`);
  });

  it('flattens a turning point instead of overshooting it', () => {
    const { points, line } = trendPaths([0, 10, 0], box, 10);
    const ys = points.map((p) => p[1]);
    expect(Math.min(...ys)).toBe(10);
    expect(Math.max(...ys)).toBe(90);
    // Both handles at the peak sit level with it, which is what keeps the curve from climbing past y=10.
    expect(line).toBe('M10,90C40,63.33 70,10 100,10C130,10 160,63.33 190,90');
  });

  it('keeps the curve between the top of the plot and the baseline', () => {
    const { line } = trendPaths([0, 10, 1, 9, 0], { width: 200, height: 60, left: 10, right: 10, top: 0, bottom: 0 }, 10);
    const pairs = line.match(/-?\d+(\.\d+)?,-?\d+(\.\d+)?/g)!.map((pair) => pair.split(',').map(Number));
    const xs = pairs.map((p) => p[0]!);
    const ys = pairs.map((p) => p[1]!);
    expect(Math.min(...xs)).toBeGreaterThanOrEqual(10);
    expect(Math.max(...xs)).toBeLessThanOrEqual(190);
    expect(Math.min(...ys)).toBeGreaterThanOrEqual(0);
    expect(Math.max(...ys)).toBeLessThanOrEqual(60);
  });
});

describe('columnRects', () => {
  it('draws heights in proportion on a zero baseline', () => {
    const rects = columnRects([5, 10], box, 10);
    expect(rects[1]!.height).toBeCloseTo(80);
    expect(rects[0]!.height).toBeCloseTo(40);
    expect(rects[0]!.y + rects[0]!.height).toBeCloseTo(90);
  });

  it('never draws a negative bar', () => {
    expect(columnRects([-3], box, 10)[0]!.height).toBe(0);
  });
});

describe('heatLevel', () => {
  it('keeps zero at zero and any real count visible', () => {
    expect(heatLevel(0, 10)).toBe(0);
    expect(heatLevel(1, 1000)).toBe(0.12);
    expect(heatLevel(10, 10)).toBe(1);
    expect(heatLevel(5, 0)).toBe(0);
  });
});
