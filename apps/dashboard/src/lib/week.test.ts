// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from 'vitest';
import { recentEdges , selection, selectionQuery } from './week.ts';

describe('recent weeks', () => {
  it('gives one ascending edge per day plus the closing Monday', () => {
    const edges = recentEdges(8, new Date(2026, 11, 5, 15));
    expect(edges).toHaveLength(57);
    expect(edges.every((e, i) => i === 0 || e > edges[i - 1])).toBe(true);
    expect(edges[0].getDay()).toBe(1);
    expect(edges[56]).toEqual(new Date(2026, 11, 7));
  });
});

describe('the week an address names', () => {
  const now = new Date(2026, 11, 9, 15);

  it('round-trips a week and a day', () => {
    for (const chosen of [{ week: 0, day: -1 }, { week: 3, day: -1 }, { week: 0, day: 2 }, { week: 40, day: 6 }]) {
      expect(selection(new URLSearchParams(selectionQuery(chosen, now)), now)).toEqual(chosen);
    }
  });

  it('falls back to this week on anything it cannot show', () => {
    for (const query of ['?week=2027-06-01', '?day=2026-13-40', '?week=yesterday', '?day=']) {
      expect(selection(new URLSearchParams(query), now)).toEqual({ week: 0, day: -1 });
    }
  });
});
