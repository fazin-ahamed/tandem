// SPDX-License-Identifier: AGPL-3.0-only
// Source health in plain words. Unknown coverage is said as unknown, never as healthy.
import type { Schemas } from './api/client.ts';
import { duration } from './format.ts';

export type Source = Schemas['SourceHealth'];
export type Gap = Schemas['Gap'];
export type Lock = Schemas['ScreenLock'];

const STATUS: Record<string, { label: string; tone: string }> = {
  ok: { label: 'Working', tone: 'is-good' },
  problem: { label: 'Problem', tone: 'is-warn' },
  unknown: { label: 'Unknown', tone: 'is-quiet' },
};

export const statusBadge = (status: string) => STATUS[status] ?? STATUS.unknown;

/** The screen lock, as the recorder last reported it. */
export function lockLine(lock: Lock | null | undefined): string {
  if (!lock) return 'Screen lock: no report kept';
  if (lock.state === 'working') return 'Screen lock is detected here';
  if (lock.state === 'unconfirmed') return 'Screen lock not confirmed yet: no lock has been seen here, so locked time may count';
  if (lock.state === 'unavailable') {
    const gap = lock.gap_seconds ? ` for ${duration(lock.gap_seconds)}` : '';
    return `The desktop’s lock state couldn’t be read${gap}, so locked time may count`;
  }
  return 'Screen lock: reported, but not understood';
}

/** A coverage problem, with the time it covers when the recorder said. */
export function gapLine(gap: Gap): string {
  const missing = gap.gap_seconds ? ` covering ${duration(gap.gap_seconds)}` : '';
  if (gap.code === 'dropped-age') return `Events too old to send were dropped${missing}`;
  if (gap.code === 'dropped-size') return `Events over the size limit were dropped${missing}`;
  return `A coverage problem was reported (${gap.code})`;
}

/** The lines under a source: what the recorder says about the screen lock, what's unknown, and what it dropped. */
export function sourceLines(source: Source): string[] {
  const lines: string[] = [];
  if (source.source_id === 'recorder') lines.push(lockLine(source.screen_lock));
  if (source.coverage_conflicted) lines.push('Conflicting coverage reports. Current coverage is unknown.');
  else if (!source.coverage_reported) lines.push('Coverage not reported. What it can see or miss isn’t known.');
  else if (source.capability_report?.state === 'stale') lines.push('Coverage report is over 24 hours old. Current coverage is unknown.');
  for (const gap of source.problems) lines.push(gapLine(gap));
  return lines;
}
