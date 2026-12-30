// SPDX-License-Identifier: AGPL-3.0-only
// Where each piece of a day sits on the timeline.
import type { Schemas } from './api/client.ts';

export type Segment = Schemas['Segment'];

const HOUR = 3_600_000;
const SHORTEST = 6 * HOUR;

/** The hours worth drawing: around the day's activity, at least six of them, never outside the day. */
export function frame(segments: Segment[], from: number, to: number): [number, number] {
  if (!segments.length) return [from, to];
  const floor = (at: number) => from + Math.floor((at - from) / HOUR) * HOUR;
  const ceil = (at: number) => from + Math.ceil((at - from) / HOUR) * HOUR;
  let first = Infinity;
  let last = -Infinity;
  for (const segment of segments) {
    first = Math.min(first, segment.start_ms);
    last = Math.max(last, segment.end_ms);
  }
  let start = floor(first);
  let end = ceil(last);
  if (end - start < SHORTEST) end = start + SHORTEST;
  if (end > to) [start, end] = [Math.max(from, to - Math.max(SHORTEST, end - start)), to];
  return [start, end];
}

/** Whole local hours to label, spaced so about `fit` of them show. */
export function ticks([start, end]: [number, number], fit = 6): number[] {
  const step = Math.max(1, Math.ceil((end - start) / HOUR / fit)) * HOUR;
  const out = [];
  for (let at = start; at <= end; at += step) out.push(at);
  return out;
}

export type Run = { start: number; end: number; segments: Segment[] };

/** Segments that touch, or sit closer than `gap`, joined into one piece to draw. */
export function runs(segments: Segment[], gap = 0): Run[] {
  const out: Run[] = [];
  for (const s of [...segments].sort((a, b) => a.start_ms - b.start_ms)) {
    const last = out.at(-1);
    if (last && s.start_ms - last.end <= gap) {
      last.end = Math.max(last.end, s.end_ms);
      last.segments.push(s);
    } else out.push({ start: s.start_ms, end: s.end_ms, segments: [s] });
  }
  return out;
}

/** Left edge and width as percentages of the frame. */
export function place(segment: Pick<Segment, 'start_ms' | 'end_ms'>, [start, end]: [number, number]) {
  const left = ((segment.start_ms - start) / (end - start)) * 100;
  const width = ((segment.end_ms - segment.start_ms) / (end - start)) * 100;
  return { left, width };
}

/** Seconds of each kind. Counted time is what the server counted in each segment, which can be part of it. */
export function totals(segments: Segment[]) {
  let you = 0;
  let shared = 0;
  // The agent segments are project-relative. Across the whole day, take
  // the union of all segments minus the extent of the human intervals.
  let union = 0;
  let human = 0;
  let end = -Infinity;
  let humanEnd = -Infinity;
  for (const s of [...segments].sort((a, b) => a.start_ms - b.start_ms)) {
    union += Math.max(0, s.end_ms - Math.max(end, s.start_ms));
    end = Math.max(end, s.end_ms);
    if (s.kind === 'agent_alone') continue;
    human += Math.max(0, s.end_ms - Math.max(humanEnd, s.start_ms));
    humanEnd = Math.max(humanEnd, s.end_ms);
    if (s.kind === 'you') you += s.counted_ms;
    else if (s.kind === 'with_agent') shared += s.counted_ms;
  }
  return { counted: (you + shared) / 1000, withAgent: shared / 1000, alone: (union - human) / 1000 };
}

export type Session = { project: string; start: number; end: number; counted: number; withAgent: number; alone: number };

/** Pieces of one project closer together than `gap` read as one sitting. Newest first, in seconds of each kind. It says
 *  only when and what kind: nothing here knows what the work was. */
export function sessions(segments: Segment[], gap = 10 * 60_000): Session[] {
  const out: Session[] = [];
  const open = new Map<string, Session>();
  for (const s of [...segments].sort((a, b) => a.start_ms - b.start_ms)) {
    let session = open.get(s.project_id);
    if (!session || s.start_ms - session.end > gap) {
      session = { project: s.project_id, start: s.start_ms, end: s.end_ms, counted: 0, withAgent: 0, alone: 0 };
      open.set(s.project_id, session);
      out.push(session);
    }
    session.end = Math.max(session.end, s.end_ms);
    if (s.kind === 'agent_alone') session.alone += s.counted_ms / 1000;
    else session.counted += s.counted_ms / 1000;
    if (s.kind === 'with_agent') session.withAgent += s.counted_ms / 1000;
  }
  return out.sort((a, b) => b.start - a.start);
}

/** The pieces a sitting is made of. */
export const piecesOf = (s: Session, segments: Segment[]) =>
  segments.filter((p) => p.project_id === s.project && p.start_ms >= s.start && p.end_ms <= s.end);

/** The same hours for every day, so one can be read against the next: from the earliest work to the latest, at least
 *  ten of them. In milliseconds after each day's midnight. */
export function sharedHours(days: { from: number; to: number; segments: Segment[] }[]): [number, number] {
  let start = Infinity;
  let end = -Infinity;
  for (const { from, to, segments } of days) {
    if (!segments.length) continue;
    const [first, last] = frame(segments, from, to);
    start = Math.min(start, first - from);
    end = Math.max(end, last - from);
  }
  if (start > end) return [9 * HOUR, 19 * HOUR];
  const short = Math.max(0, 10 * HOUR - (end - start));
  end = Math.min(24 * HOUR, end + short);
  return [Math.max(0, Math.min(start, end - 10 * HOUR)), end];
}

export type Slot = { start: number; you: boolean; agent: '' | 'with' | 'alone' };

/** The frame cut into equal slots, for square lanes. A slot shows a kind once at least a third of it was that kind;
 *  with-agent time fills both lanes, and the agent alone shows hollow only where it ran without you. */
export function slots(segments: Segment[], [start, end]: [number, number], size = 30 * 60_000): Slot[] {
  if (!(size > 0) || !(end > start)) return [];
  const count = Math.ceil((end - start) / size);
  const human = new Float64Array(count);
  const shared = new Float64Array(count);
  const alone = new Float64Array(count);
  for (const s of segments) {
    // Segment order, additive overlaps across projects and full-sized final slot are intentionally unchanged.
    const first = Math.max(0, Math.floor((s.start_ms - start) / size));
    const last = Math.min(count, Math.ceil((s.end_ms - start) / size));
    for (let i = first; i < last; i++) {
      const a = start + i * size;
      const ms = Math.max(0, Math.min(s.end_ms, a + size) - Math.max(s.start_ms, a));
      if (s.kind === 'you') human[i] += ms;
      else if (s.kind === 'with_agent') {
        human[i] += ms;
        shared[i] += ms;
      } else if (s.kind === 'agent_alone') alone[i] += ms;
    }
  }
  const threshold = size / 3;
  return Array.from({ length: count }, (_, i) => ({
    start: start + i * size,
    you: human[i] >= threshold,
    agent: shared[i] >= threshold ? 'with' : alone[i] >= threshold ? 'alone' : '',
  }));
}
