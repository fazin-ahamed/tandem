// SPDX-License-Identifier: AGPL-3.0-only
import { reasonNames } from './overview.ts';
import type { Segment, Session } from './timeline.ts';

export type Row = {
  start: number; end: number; ms: number; label: string; agent: boolean;
  basis: 'direct' | 'inferred' | 'unclassified' | 'agent' | 'gap';
};

/** Reconcile one project in integer milliseconds. Runtime and credited time have different units
 * when a weight is applied. Missing evidence says nothing about whether someone was away. */
export function receipt(s: Session, segments: Segment[]) {
  const rows: Row[] = [];
  let cursor = s.start, counted = 0, direct = 0, inferred = 0, runtime = 0, shared = 0, gaps = 0;
  function gap(end: number) {
    if (end <= cursor) return;
    gaps += end - cursor;
    rows.push({start: cursor, end, ms: 0, basis: 'gap', label: 'No project evidence', agent: false});
  }
  const pieces = segments.filter(p => p.project_id === s.project && p.end_ms > s.start && p.start_ms < s.end)
    .sort((a,b) => a.start_ms - b.start_ms);
  for (const p of pieces) {
    const {start_ms: start, end_ms: end, kind} = p;
    const wall = end - start;
    // This response must already include exact weighted cuts. Never rescale part of a stale row.
    if (start < cursor || end > s.end || wall <= 0 || ![start,end,p.counted_ms].every(Number.isSafeInteger)
      || p.counted_ms < 0 || p.counted_ms > wall || !['you','with_agent','agent_alone'].includes(kind)) return null;
    gap(start);
    cursor = end;
    const agent = kind !== 'you';
    const alone = kind === 'agent_alone';
    const basis = alone ? 'agent' : p.credit_kind === 'direct' || p.credit_kind === 'inferred' ? p.credit_kind : 'unclassified';
    const label = alone ? 'Only agent activity observed' : reasonNames.get(p.reason ?? '') ?? 'Project work';
    const ms = alone ? 0 : p.counted_ms;
    rows.push({start,end,ms,label,agent,basis});
    counted += ms;
    if (basis === 'direct') direct += ms;
    if (basis === 'inferred') inferred += ms;
    if (agent) runtime += wall;
    if (kind === 'with_agent') shared += wall;
  }
  if (!rows.length || counted !== Math.round(s.counted*1000) || runtime-shared !== Math.round(s.alone*1000)) return null;
  gap(s.end);
  return { rows, counted, direct, inferred, runtime, shared, gaps, covered: s.end - s.start - gaps };
}

/** No rounding carry between the timeline and the disclosure. */
export function exact(ms: number) {
  const parts: string[] = [];
  if (ms >= 3600000) parts.push(Math.floor(ms / 3600000) + 'h');
  if (ms % 3600000 >= 60000) parts.push(Math.floor(ms % 3600000 / 60000) + 'm');
  if (ms % 60000 || ms === 0) parts.push(ms % 60000 / 1000 + 's');
  return parts.join(' ');
}
