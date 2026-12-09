// SPDX-License-Identifier: AGPL-3.0-only
// What can honestly be said about a connected computer. Hearing from it lately is not the same as it recording now.
import type { Schemas } from './api/client.ts';

export type DeviceState = { label: string; tone: 'is-good' | 'is-warn' | 'is-quiet' };

const RECENT_MS = 15 * 60_000;

export function deviceState(health: Schemas['DeviceHealth'] | undefined, now = Date.now()): DeviceState {
  if (!health?.last_reported_at) return { label: 'Nothing received yet', tone: 'is-quiet' };
  if (health.sources.some((s) => s.status === 'problem')) return { label: 'Needs attention', tone: 'is-warn' };
  return now - Date.parse(health.last_reported_at) < RECENT_MS
    ? { label: 'Heard from just now', tone: 'is-good' }
    : { label: 'Quiet or offline', tone: 'is-quiet' };
}
