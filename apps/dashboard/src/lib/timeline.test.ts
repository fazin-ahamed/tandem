// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from 'vitest';
import { frame, place, sessions, slots, ticks, totals, type Segment } from './timeline.ts';

const H = 3_600_000;
const day = 24 * H;
const seg = (kind: Segment['kind'], from: number, to: number, project = 'p', share = 1): Segment => ({
  kind, start_ms: from * H, end_ms: to * H, project_id: project, counted_ms: (to - from) * H * share,
});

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

  it('counts only the counted share of a segment', () => {
    expect(totals([seg('you', 0, 1, 'p', 0.25)])).toMatchObject({ counted: 900 });
  });

  it('joins close pieces of one project into a sitting, newest first, without mixing projects', () => {
    const found = sessions([seg('you', 9, 10), seg('with_agent', 10.1, 10.5), seg('you', 10.2, 10.3, 'q'), seg('agent_alone', 12, 13)]);
    expect(found.map((s) => [s.project, s.start / H, s.end / H, s.counted, s.withAgent, s.alone])).toEqual([
      ['p', 12, 13, 0, 0, 3600],
      ['q', 10.2, 10.3, expect.closeTo(360), 0, 0],
      ['p', 9, 10.5, expect.closeTo(5040), expect.closeTo(1440), 0],
    ]);
  });
});

describe('slots', () => {
  const M = 60_000;
  const seg = (start: number, end: number, kind: 'you' | 'with_agent' | 'agent_alone') => ({ start_ms: start * M, end_ms: end * M, counted_ms: (end - start) * M, kind, project_id: 'p' });
  it('fills a slot once a third of it was that kind', () => {
    const out = slots([seg(0, 5, 'you'), seg(30, 50, 'with_agent'), seg(60, 90, 'agent_alone')], [0, 120 * M]);
    expect(out.map((s) => [s.you, s.agent])).toEqual([
      [false, ''],
      [true, 'with'],
      [false, 'alone'],
      [false, ''],
    ]);
  });
});
