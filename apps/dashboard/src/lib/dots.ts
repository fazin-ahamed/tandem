// SPDX-License-Identifier: AGPL-3.0-only
// Time drawn as dots on still water. Works out what each dot shows, so it can be checked without a browser.
import type { Run } from './timeline.ts';

export type Shade = 'you' | 'with' | 'alone' | 'water' | 'faint';
export type Dot = { x: number; y: number; shade: Shade; size: number };
/** Both lanes in pixels: how thick each is, how far they overlap, and where yours starts. */
export type Lanes = { top: number; thick: number; overlap: number };
export type Stretch = { from: number; to: number };

export const stretches = (runs: Pick<Run, 'start' | 'end'>[], [start, end]: [number, number], width: number): Stretch[] =>
  runs.map((run) => ({ from: ((run.start - start) / (end - start)) * width, to: ((run.end - start) / (end - start)) * width }));

/** The whole sheet rises and falls a little, so the streams lie on water and not on a ruler. */
const sway = (x: number) => 4 * Math.sin(x * 0.011) + 2.5 * Math.sin(x * 0.027 + 1);

/** How much of a dot's own width was busy, and how far it is from the nearer end. */
function busy(all: Stretch[], x: number, cell: number) {
  let part = 0;
  let edge = 0;
  let long = 0;
  for (const { from, to } of all) {
    const shared = Math.min(to, x + cell / 2) - Math.max(from, x - cell / 2);
    if (shared <= part) continue;
    part = shared;
    edge = Math.min(x - from, to - x);
    long = to - from;
  }
  return { part: Math.min(1, part / cell), edge, long };
}

/** Every dot of the picture. A stretch too short for a dot of its own still gets a small one, so nothing goes missing. */
export function ribbon(you: Stretch[], agent: Stretch[], lanes: Lanes, width: number, height: number, cell: number): Dot[] {
  const out: Dot[] = [];
  const row = cell * 0.87;
  const lower = lanes.top + lanes.thick - lanes.overlap;
  const middle = lanes.top + lanes.thick / 2;
  for (let r = 0, y = row / 2; y < height; r++, y += row) {
    const mine = y > lanes.top && y < lanes.top + lanes.thick;
    const its = y > lower && y < lower + lanes.thick;
    for (let x = r % 2 ? cell : cell / 2; x < width; x += cell) {
      const a = mine ? busy(you, x, cell) : null;
      const b = its ? busy(agent, x, cell) : null;
      let human = a?.part ?? 0;
      if (a && human && a.long > cell * 4) {
        // Your ends are round, like you are.
        const round = Math.min(lanes.thick / 2, a.long / 2);
        if (a.edge < round && Math.hypot(round - a.edge, y - middle) > round + cell * 0.2) human = 0;
      }
      const machine = b?.part ?? 0;
      const part = Math.max(human, machine);
      if (part) out.push({ x, y: y + sway(x), shade: human && machine ? 'with' : human ? 'you' : 'alone', size: 0.22 + 0.18 * part });
      else out.push({ x, y: y + sway(x), shade: 'water', size: 0.1 + 0.035 * Math.sin(x * 0.021 + y * 0.05) + 0.02 * Math.sin(x * 0.05 - y * 0.03) });
    }
  }
  return out;
}

/** Two pictures of one sheet: where only the first has a stream, it shows as a shadow of itself. */
export const shadowed = (all: Dot[], lit: Dot[]): Dot[] =>
  all.map((dot, i) => (lit[i].shade === 'water' && dot.shade !== 'water' ? { ...dot, shade: 'faint' } : lit[i]));

export type Day = { you: number; with: number; alone: number };
/** Between two days the water eases from one height to the other. Around each day's middle it stands at that day's own. */
export function level(values: number[], at: number): number {
  const left = Math.min(values.length - 1, Math.max(0, Math.floor(at)));
  const right = Math.min(values.length - 1, left + 1);
  const t = Math.min(1, Math.max(0, (at - left - 0.08) / 0.84));
  return values[left] + (values[right] - values[left]) * t * t * (3 - 2 * t);
}

/** A run of days as one stream. Counted time rises above the line, the agent's own hangs below it, both to one scale. */
export function wake(days: Day[], width: number, height: number, cell: number): Dot[] {
  const out: Dot[] = [];
  const row = cell * 0.87;
  const up = Math.max(...days.map((d) => d.you + d.with), 0);
  const down = Math.max(...days.map((d) => d.alone), 0);
  const scale = up + down ? (height - 30) / (up + down) : 0;
  const line = up + down ? 15 + up * scale : height / 2;
  const of = { you: days.map((d) => d.you), with: days.map((d) => d.with), alone: days.map((d) => d.alone) };
  for (let r = 0, y = row / 2; y < height; r++, y += row)
    for (let x = r % 2 ? cell : cell / 2; x < width; x += cell) {
      const at = (x / width) * days.length - 0.5;
      const both = level(of.with, at) * scale;
      const top = both + level(of.you, at) * scale;
      const low = level(of.alone, at) * scale;
      const above = line - y;
      const shore = Math.min(1, (x + cell) / 26, (width - x + cell) / 26);
      const sunk = Math.min(top - above, low + above);
      const spot = { x, y: y + 0.6 * sway(x) };
      const calm = 0.1 + 0.035 * Math.sin(x * 0.021 + y * 0.05);
      // Dots grow over the first row and a half, so the edge is a soft curve and not a staircase.
      if (sunk > 0) out.push({ ...spot, shade: above < 0 ? 'alone' : above < both ? 'with' : 'you', size: Math.min(0.42, calm + (0.24 * sunk) / cell) * shore });
      else out.push({ ...spot, shade: 'water', size: calm * shore });
    }
  return out;
}

/** A small body of water filled to `full`, the bottom `shared` of it orange. */
export function pond(full: number, shared: number, width: number, height: number, cell: number): Dot[] {
  const out: Dot[] = [];
  const row = cell * 0.87;
  const deep = height * full;
  for (let r = 0, up = row / 2; up < deep; r++, up += row)
    for (let x = r % 2 ? 0 : cell / 2; x < width + cell; x += cell) {
      // The whole sheet bends, least at the bottom, so every row stays whole.
      const bend = (up / deep) * (4.5 * Math.sin(x * 0.035 + full * 9) + 2 * Math.sin(x * 0.08));
      out.push({ x, y: height - up + bend, shade: up < deep * shared ? 'with' : 'alone', size: Math.min(0.42, 0.2 + (0.13 * (deep - up)) / cell) });
    }
  return out;
}
