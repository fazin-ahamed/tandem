// SPDX-License-Identifier: AGPL-3.0-only
// Time drawn as smooth hills. Works out their heights, so they can be checked without a browser.
import type { Segment } from './timeline.ts';

/** What stands at one place: you on your own, you with your agent, and the agent by itself. */
export type Band = { you: number; with: number; alone: number };

/** A smooth line through the middle of every place. It never goes above or below the two it runs between. */
export function smooth(values: number[]): (at: number) => number {
  const last = values.length - 1;
  const step = values.slice(1).map((value, i) => value - values[i]);
  const lean = values.map((_, i) => (i === 0 || i === last || step[i - 1] * step[i] <= 0 ? 0 : 2 / (1 / step[i - 1] + 1 / step[i])));
  return (at) => {
    const x = at - 0.5;
    if (last < 0) return 0;
    if (x <= 0) return values[0];
    if (x >= last) return values[last];
    const i = Math.floor(x);
    const t = x - i;
    const t2 = t * t;
    const t3 = t2 * t;
    return (2 * t3 - 3 * t2 + 1) * values[i] + (t3 - 2 * t2 + t) * lean[i] + (3 * t2 - 2 * t3) * values[i + 1] + (t3 - t2) * lean[i + 1];
  };
}

/** A part with anything in it is at least this full, so a short moment doesn't go missing. */
const SEEN = 0.6;

/** A stretch of the clock cut into `count` even parts, and how much of each was busy, from 0 to 1. Projects that ran at
 *  the same time count once: orange is where you and any agent were both at it. */
export function busy(segments: Segment[], [start, end]: [number, number], count: number): Band[] {
  const out = Array.from({ length: count }, () => ({ you: 0, with: 0, alone: 0 }));
  const size = (end - start) / count;
  if (!(size > 0)) return out;
  const turns = segments.flatMap((s) => {
    const human = s.kind === 'agent_alone' ? 0 : 1;
    const agent = s.kind === 'you' ? 0 : 1;
    return [{ at: s.start_ms, human, agent }, { at: s.end_ms, human: -human, agent: -agent }];
  }).sort((a, b) => a.at - b.at);
  let human = 0;
  let agent = 0;
  turns.forEach((turn, i) => {
    human += turn.human;
    agent += turn.agent;
    const from = Math.max(start, turn.at);
    const to = Math.min(end, turns[i + 1]?.at ?? turn.at);
    if (to <= from || !(human || agent)) return;
    const kind = human && agent ? 'with' : human ? 'you' : 'alone';
    for (let part = Math.floor((from - start) / size); part < count && start + part * size < to; part++)
      out[part][kind] += (Math.min(to, start + (part + 1) * size) - Math.max(from, start + part * size)) / size;
  });
  for (const band of out) {
    const mine = band.you + band.with;
    if (mine && mine < SEEN) { band.you *= SEEN / mine; band.with *= SEEN / mine; }
    if (band.alone) band.alone = Math.max(SEEN, band.alone);
  }
  return out;
}

/** Rounds the shoulders of every hill by letting each part run a little into the ones beside it. */
export function soften(bands: Band[], reach = 2): Band[] {
  const weights = Array.from({ length: reach * 4 + 1 }, (_, i) => Math.exp(-(((i - reach * 2) / reach) ** 2) / 2));
  const sum = weights.reduce((a, b) => a + b, 0);
  const of = (kind: keyof Band, i: number) => weights.reduce((total, weight, j) => total + weight * (bands[i + j - reach * 2]?.[kind] ?? 0), 0) / sum;
  return bands.map((_, i) => ({ you: of('you', i), with: of('with', i), alone: of('alone', i) }));
}
