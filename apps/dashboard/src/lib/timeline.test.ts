// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from 'vitest';
import { frame, place, ticks, totals, type Segment } from './timeline.ts';

const H = 3_600_000;
const day = 24 * H;
const seg = (kind: Segment['kind'], from: number, to: number): Segment => ({ kind, start_ms: from * H, end_ms: to * H, project_id: 'p' });

describe('timeline', () => {
  it('frames the activity in whole hours, at least six of them', () => {
    expect(frame([seg('you', 9.5, 10)], 0, day)).toEqual([9 * H, 15 * H]);
    expect(frame([seg('you', 8, 9), seg('agent_alone', 17, 18.25)], 0, day)).toEqual([8 * H, 19 * H]);
  });

  it('stays inside the day', () => {
    expect(frame([seg('you', 22, 23)], 0, day)).toEqual([18 * H, day]);
    expect(frame([], 0, day)).toEqual([0, day]);
  });

  it('places segments and labels about six hours', () => {
    expect(place(seg('you', 9, 12), [9 * H, 15 * H])).toEqual({ left: 0, width: 50 });
    expect(ticks([9 * H, 15 * H]).length).toBe(7);
    expect(ticks([0, day])).toEqual([0, 4, 8, 12, 16, 20, 24].map((h) => h * H));
  });

  it('counts your time with and without the agent, and keeps agent-alone apart', () => {
    expect(totals([seg('you', 0, 1), seg('with_agent', 1, 2), seg('agent_alone', 2, 5)])).toEqual({
      counted: 7200,
      withAgent: 3600,
      alone: 10800,
    });
  });
});
