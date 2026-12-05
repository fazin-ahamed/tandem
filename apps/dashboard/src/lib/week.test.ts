// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from 'vitest';
import { recentEdges } from './week.ts';

describe('recent weeks', () => {
  it('gives one ascending edge per day plus the closing Monday', () => {
    const edges = recentEdges(8, new Date(2026, 11, 5, 15));
    expect(edges).toHaveLength(57);
    expect(edges.every((e, i) => i === 0 || e > edges[i - 1])).toBe(true);
    expect(edges[0].getDay()).toBe(1);
    expect(edges[56]).toEqual(new Date(2026, 11, 7));
  });
});
