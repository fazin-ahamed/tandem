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
  let start = floor(Math.min(...segments.map((s) => s.start_ms)));
  let end = ceil(Math.max(...segments.map((s) => s.end_ms)));
  if (end - start < SHORTEST) end = start + SHORTEST;
  if (end > to) [start, end] = [Math.max(from, to - Math.max(SHORTEST, end - start)), to];
  return [start, end];
}

/** Whole local hours to label, spaced so about six fit. */
export function ticks([start, end]: [number, number]): number[] {
  const step = Math.max(1, Math.ceil((end - start) / HOUR / 6)) * HOUR;
  const out = [];
  for (let at = start; at <= end; at += step) out.push(at);
  return out;
}

/** Left edge and width as percentages of the frame. */
export function place(segment: Segment, [start, end]: [number, number]) {
  const left = ((segment.start_ms - start) / (end - start)) * 100;
  const width = ((segment.end_ms - segment.start_ms) / (end - start)) * 100;
  return { left, width };
}

/** Seconds of each kind. */
export function totals(segments: Segment[]) {
  const sum = (kind: Segment['kind']) =>
    segments.filter((s) => s.kind === kind).reduce((a, s) => a + s.end_ms - s.start_ms, 0) / 1000;
  const you = sum('you');
  const withAgent = sum('with_agent');
  return { counted: you + withAgent, withAgent, alone: sum('agent_alone') };
}
