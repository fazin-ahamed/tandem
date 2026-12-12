// SPDX-License-Identifier: AGPL-3.0-only
// The personal breakdown in words. A missing part is said plainly, never filled in.
import type { Schemas } from './api/client.ts';
import { sourceName } from './format.ts';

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

/** What a part is called. A known tool is shown by its name; any other reported value as it was sent. */
export function partLabel(part: Part, dimension = ''): string {
  if (part.state === 'reported') return part.value ? sourceName(part.value) : 'Not reported';
  if (part.state === 'detail_expired') return 'Detail no longer kept';
  return dimension === 'harness' ? 'No agent run' : 'Not reported';
}

/** A part the recorder didn't attribute: shown quieter than a reported value. */
export const isMissing = (part: Part): boolean => part.state !== 'reported';

const share = new Intl.NumberFormat(undefined, { style: 'percent', maximumFractionDigits: 0 });

/** A part's share of its total. A sliver says so rather than reading as none. */
export const percent = (fraction: number): string => (fraction > 0 && fraction < 0.01 ? '<1%' : share.format(fraction));

const count = new Intl.NumberFormat('en', { notation: 'compact', maximumFractionDigits: 1 });

/** Lines and tokens in words. A figure nothing reported says so rather than showing zero. */
export function producedRows(p: Schemas['Produced']): { label: string; value: string; missing: boolean }[] {
  const row = (label: string, figure: number | null | undefined, note = '') => ({
    label,
    value: figure == null ? 'Not reported' : count.format(figure) + note,
    missing: figure == null,
  });
  const partial = p.runs_with_tokens < p.runs_ended ? ` from ${p.runs_with_tokens} of ${p.runs_ended} runs` : '';
  return [
    row('Lines added', p.agent_lines_added),
    row('Lines removed', p.agent_lines_removed),
    row('Tokens read', p.input_tokens, partial),
    row('Tokens written', p.output_tokens, partial),
  ];
}
