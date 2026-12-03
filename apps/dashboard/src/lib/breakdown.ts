// SPDX-License-Identifier: AGPL-3.0-only
// The personal breakdown in words. A missing part is said plainly, never filled in.
import type { Schemas } from './api/client.ts';

export type Part = Schemas['Part'];
export type Dimension = Schemas['Dimension'];

const TITLES: Record<string, string> = {
  editor: 'Editor',
  language: 'Language',
  os: 'Operating system',
  harness: 'Agent',
  model: 'Model',
};

export const dimensionTitle = (name: string): string => TITLES[name] ?? name;

/** What a part is called. A reported value is shown as it was sent. */
export function partLabel(part: Part): string {
  if (part.state === 'reported') return part.value ?? 'Not reported';
  if (part.state === 'detail_expired') return 'Detail no longer kept';
  return 'Not reported';
}

/** A part the recorder didn't attribute: shown quieter than a reported value. */
export const isMissing = (part: Part): boolean => part.state !== 'reported';
