// SPDX-License-Identifier: AGPL-3.0-only
// Chart maths shared by the dashboard's charts, ported from the owner's own UI library. The d3 scale and
// monotone-curve calls are replaced with plain arithmetic, so the charts stay dependency-free SVG.

/**
 * Charts draw into this fixed unit space and let CSS stretch it, which keeps the geometry independent of how
 * wide the card happens to be.
 */
export const PLOT_WIDTH = 1000;

export type Box = {
  width: number;
  height: number;
  left: number;
  right: number;
  top: number;
  bottom: number;
};

/** The smallest "round" number (1, 2, 2.5, 5 times a power of ten) at or above `max`. */
export function niceMax(max: number): number {
  if (!Number.isFinite(max) || max <= 0) return 1;
  const exponent = Math.floor(Math.log10(max));
  const base = 10 ** exponent;
  const fraction = max / base;
  const step = [1, 2, 2.5, 5, 10].find((candidate) => fraction <= candidate + 1e-9) ?? 10;
  return step * base;
}

/** The inner drawing area of a box, and the scale that maps a value onto it from a zero baseline. */
function frame(box: Box, max: number) {
  const innerWidth = box.width - box.left - box.right;
  const innerHeight = box.height - box.top - box.bottom;
  const baseline = box.top + innerHeight;
  const span = max > 0 ? max : 1;
  return {
    innerWidth,
    baseline,
    /** Value to y. Values below zero sit on the baseline; the charts measure counts, not deltas. */
    y: (value: number) => baseline - (Math.max(0, value) / span) * innerHeight,
  };
}

const round = (n: number) => Math.round(n * 100) / 100;

/**
 * Tangent at each point for a monotone cubic curve (Fritsch and Carlson). A turning point goes flat instead of
 * overshooting, so the drawn line never invents a value between two readings.
 */
function tangents(xs: number[], ys: number[]): number[] {
  const slopes = xs.slice(1).map((x, i) => {
    const run = x - xs[i]!;
    return run ? (ys[i + 1]! - ys[i]!) / run : 0;
  });
  const m = xs.map((_, i) =>
    i === 0 ? slopes[0]! : i === xs.length - 1 ? slopes[slopes.length - 1]! : slopes[i - 1]! * slopes[i]! <= 0 ? 0 : (slopes[i - 1]! + slopes[i]!) / 2,
  );
  for (let i = 0; i < slopes.length; i++) {
    const s = slopes[i]!;
    if (s === 0) {
      m[i] = 0;
      m[i + 1] = 0;
      continue;
    }
    const length = Math.hypot(m[i]! / s, m[i + 1]! / s);
    if (length > 3) {
      m[i] = (3 * s * (m[i]! / s)) / length;
      m[i + 1] = (3 * s * (m[i + 1]! / s)) / length;
    }
  }
  return m;
}

/** A cubic path through the points, one Bezier per pair, with the tangents above. */
function curve(points: [number, number][]): string {
  if (points.length < 2) return '';
  const xs = points.map((p) => p[0]);
  const ys = points.map((p) => p[1]);
  const m = tangents(xs, ys);
  let d = `M${round(xs[0]!)},${round(ys[0]!)}`;
  for (let i = 0; i < xs.length - 1; i++) {
    const dx = (xs[i + 1]! - xs[i]!) / 3;
    d += `C${round(xs[i]! + dx)},${round(ys[i]! + dx * m[i]!)} ${round(xs[i + 1]! - dx)},${round(ys[i + 1]! - dx * m[i + 1]!)} ${round(xs[i + 1]!)},${round(ys[i + 1]!)}`;
  }
  return d;
}

/** Line and filled-area paths for `values`, evenly spaced across the inner width, on a zero baseline. */
export function trendPaths(values: number[], box: Box, max: number) {
  const { innerWidth, baseline, y } = frame(box, max);
  const x = (index: number) =>
    box.left + (values.length <= 1 ? innerWidth / 2 : (index / (values.length - 1)) * innerWidth);
  const points = values.map((value, index) => [x(index), y(value)] as [number, number]);
  const line = curve(points);
  const last = points[points.length - 1];
  const first = points[0];
  const area = line && last && first ? `${line}L${round(last[0])},${round(baseline)}L${round(first[0])},${round(baseline)}Z` : '';
  return { points, line, area };
}

/** Bar rectangles for a vertical column chart on a zero baseline. */
export function columnRects(values: number[], box: Box, max: number, gap = 0.3) {
  const { innerWidth, baseline, y } = frame(box, max);
  const slot = innerWidth / Math.max(values.length, 1);
  const barWidth = slot * (1 - gap);
  return values.map((value, index) => {
    const top = y(Math.max(0, value));
    return {
      x: box.left + index * slot + (slot - barWidth) / 2,
      y: top,
      width: barWidth,
      height: Math.max(0, baseline - top),
    };
  });
}

/**
 * Share of the strongest cell, 0 to 1, for a heat map. A cell of zero stays at zero so an empty hour never
 * looks faintly busy; any real count gets at least 0.12 so it stays visible.
 */
export function heatLevel(value: number, max: number): number {
  if (!(max > 0) || !(value > 0)) return 0;
  return Math.min(1, Math.max(0.12, value / max));
}
