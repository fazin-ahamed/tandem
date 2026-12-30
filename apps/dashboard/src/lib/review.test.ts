// SPDX-License-Identifier: AGPL-3.0-only
import { expect, test } from 'vitest';
import { approvedBefore, bare, beside, checkDays, dates, picture, totals, waited } from './review.ts';

const days = [
  { date: '2026-12-14', you_ms: 3_600_000, with_ms: 1_800_000, alone_ms: 600_000 },
  { date: '2026-12-15', you_ms: 0, with_ms: 0, alone_ms: 60_000 },
];

test('a UTC day keeps its own date in every time zone', () => {
  const drawn = picture(days);
  expect(drawn.dates.map((d) => [d.getMonth(), d.getDate()])).toEqual([[11, 14], [11, 15]]);
  expect(drawn.days[0]).toEqual({ counted: 5400, withAgent: 1800, alone: 600 });
});

test('the parts of a project add up without the agent alone', () => {
  const sum = totals(days);
  expect(sum).toEqual({ you: 3_600_000, with: 1_800_000, alone: 660_000 });
});

test('waiting is told in whole days', () => {
  const now = Date.parse('2026-12-20T12:00:00Z');
  expect(waited('2026-12-20T01:00:00Z', now)).toBe('Today');
  expect(waited('2026-12-19T11:00:00Z', now)).toBe('1 day');
  expect(waited('2026-12-10T11:00:00Z', now)).toBe('10 days');
});

test('links read the way people say them', () => {
  expect(bare('https://www.kelp.example.com/')).toBe('kelp.example.com');
});

test('daily checks enforce the exact UTC window and keep agent time separate', () => {
  const from_ms = Date.parse('2026-12-14T22:30:00Z');
  const it = { days, from_ms, to_ms: from_ms + 7_200_000, total_ms: 5_400_000 };
  expect(checkDays(it)).toBe('balanced');
  expect(checkDays({ ...it, days: null })).toBe('unavailable');
  expect(checkDays({ ...it, total_ms: it.total_ms + 1 })).toBe('inconsistent');
  expect(checkDays({ ...it, from_ms: from_ms + 1 })).toBe('inconsistent');
  expect(checkDays({ ...it, days: [...days, days[1]] })).toBe('inconsistent');
});

test('long lists of dates stay short', () => {
  expect(dates([])).toBe('');
  expect(dates(['2026-12-14'])).toBe('Dec 14');
  expect(dates(['2026-12-14', '2026-12-15'])).toBe('Dec 14 and Dec 15');
  expect(dates(['2026-12-10', '2026-12-11', '2026-12-12', '2026-12-13'], 3)).toBe('Dec 10, Dec 11 and 2 more');
});

test('commits sit beside the counted days, with the gaps between them', () => {
  expect(beside([], [])).toEqual([]);
  const rows = beside(days, [{ date: '2026-12-17', commits: 3, arrived: 2 }]);
  expect(rows.map((r) => r.date)).toEqual(['2026-12-14', '2026-12-15', '2026-12-16', '2026-12-17']);
  expect(rows[0]).toMatchObject({ you: 3_600_000, with: 1_800_000, commits: 0 });
  expect(rows[2]).toMatchObject({ you: 0, with: 0, commits: 0, arrived: 0 });
  expect(rows[3]).toMatchObject({ commits: 3, arrived: 2 });
});

test('an approval elsewhere may not say for how long', () => {
  const earlier = { program: 'Boba Drops', approved_at: '2026-12-02T12:00:00Z' };
  expect(approvedBefore({ ...earlier, counted_ms: 18_000_000 })).toBe('Boba Drops approved it for 5h 0m on Dec 2');
  expect(approvedBefore({ ...earlier, counted_ms: null })).toBe('Boba Drops approved it on Dec 2');
});
