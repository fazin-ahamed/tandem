// SPDX-License-Identifier: AGPL-3.0-only
// The dot chart: each column holds 30 dots. Bottom up: your own time, then counted time with your agent, then the
// agent running alone, drawn hollow because it isn't counted. One dot is the smallest tidy number of minutes that
// lets the longest day fit.

export const DOTS = 30;
const UNITS = [1, 2, 5, 10, 15, 20, 30, 60];

export type DayTotals = { counted: number; withAgent: number; alone: number };
export type DotKind = '' | 'is-you' | 'is-tandem' | 'is-solo';

export function dotUnit(days: DayTotals[], count = DOTS): number {
  const longest = Math.max(0, ...days.map((d) => d.counted + d.alone)) / 60;
  return UNITS.find((minutes) => longest / minutes <= count) ?? Math.ceil(longest / count);
}

export function dotColumn(day: DayTotals, unit: number, count = DOTS): DotKind[] {
  // Any time at all shows at least one dot.
  const dots = (seconds: number) => (seconds > 0 ? Math.max(1, Math.round(seconds / 60 / unit)) : 0);
  const counted = dots(day.counted);
  const yours = Math.min(counted, dots(day.counted - day.withAgent));
  const hollow = dots(day.alone);
  return Array.from({ length: count }, (_, i) =>
    i < yours ? 'is-you' : i < counted ? 'is-tandem' : i < counted + hollow ? 'is-solo' : '',
  );
}
