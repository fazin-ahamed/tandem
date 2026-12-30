// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from 'vitest';
import { frame, piecesOf, place, runs, sessions, sharedHours, slots, ticks, totals, type Segment } from './timeline.ts';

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

  it('puts every day on the same hours, at least ten of them', () => {
    const at = (n: number, segments: Segment[]) => ({ from: n * day, to: (n + 1) * day, segments });
    expect(sharedHours([at(0, [seg('you', 9.5, 10)]), at(1, [seg('you', 24 + 13, 24 + 21.5)]), at(2, [])])).toEqual([9 * H, 22 * H]);
    expect(sharedHours([at(0, [seg('you', 22, 23)])])).toEqual([14 * H, day]);
    expect(sharedHours([at(0, [])])).toEqual([9 * H, 19 * H]);
  });

  it('finds the pieces of one sitting and no other', () => {
    const all = [seg('you', 9, 10), seg('with_agent', 10, 11), seg('you', 9, 10, 'q'), seg('you', 15, 16)];
    const first = sessions(all).find((s) => s.project === 'p' && s.start === 9 * H)!;
    expect(piecesOf(first, all)).toEqual(all.slice(0, 2));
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

  it('excludes human extent across projects and counts concurrent agents once', () => {
    expect(totals([seg('agent_alone', 2, 5, 'a'), seg('agent_alone', 1, 4, 'b'), seg('you', 0, 2, 'c', 0.5)])).toEqual({
      counted: 3600, withAgent: 0, alone: 10800,
    });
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

describe('runs', () => {
  it('joins pieces that touch or nearly touch, across projects, and keeps real breaks', () => {
    const out = runs([seg('with_agent', 10, 11), seg('you', 9, 10, 'q'), seg('you', 11.01, 12), seg('you', 14, 15)], 0.02 * H);
    expect(out.map((r) => [r.start / H, r.end / H, r.segments.length])).toEqual([[9, 12, 3], [14, 15, 1]]);
  });

  it('keeps the end of a long piece when a shorter one starts inside it', () => {
    expect(runs([seg('you', 9, 12), seg('you', 10, 11)])).toMatchObject([{ start: 9 * H, end: 12 * H }]);
    expect(runs([])).toEqual([]);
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

describe('dense timelines', () => {
  it('frames a day without passing its segments as function arguments', () => {
    const one = seg('you', 9, 10);
    expect(frame(Array<Segment>(200_000).fill(one), 0, day)).toEqual([9 * H, 15 * H]);
  });

  it('keeps DST-sized days, additive project overlap and the full last slot', () => {
    const hour = 3_600_000;
    expect(slots([], [0, 23 * hour])).toHaveLength(46);
    expect(slots([], [0, 25 * hour])).toHaveLength(50);
    const inputs = [
      seg('with_agent', 1, 1.1, 'a'),
      seg('with_agent', 1, 1.1, 'b'),
      seg('agent_alone', 1.1, 1.5, 'c'),
    ];
    // The final slot starts at 1h and still ends at 1.5h, despite the frame ending at 1.15h.
    // Two 6m overlaps add to 12m; that reaches 10m and takes priority over 'alone'.
    expect(slots(inputs, [0, 1.15 * hour]).at(-1)).toEqual({ start: hour, you: true, agent: 'with' });
  });

  it('matches the original overlap sums on held-out mixed, partial and outside intervals', () => {
    let seed = 0xf04116af;
    const rnd = (n: number) => {
      seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0;
      return seed % n;
    };
    const kinds = ['you', 'with_agent', 'agent_alone'] as const;
    for (let t = 0; t < 160; t++) {
      const start = rnd(100) - 50;
      const end = start + 1 + rnd(300);
      const size = 1 + rnd(65);
      const inputs = Array.from({ length: rnd(110) }, (_, i): Segment => {
        const a = start - 200 + rnd(700);
        const b = a + rnd(120);
        return { start_ms: a, end_ms: b, counted_ms: rnd(120), project_id: String(i % 3), kind: kinds[rnd(3)] };
      });
      const expected = [];
      for (let a = start; a < end; a += size) {
        const sum = (included: Segment['kind'][]) => inputs.filter((s) => included.includes(s.kind))
          .reduce((n, s) => n + Math.max(0, Math.min(s.end_ms, a + size) - Math.max(s.start_ms, a)), 0);
        expected.push({ start: a, you: sum(['you', 'with_agent']) >= size / 3,
          agent: sum(['with_agent']) >= size / 3 ? 'with' : sum(['agent_alone']) >= size / 3 ? 'alone' : '' });
      }
      expect(slots(inputs, [start, end], size)).toEqual(expected);
    }
  });
});
