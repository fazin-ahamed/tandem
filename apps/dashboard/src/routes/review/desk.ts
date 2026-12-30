// SPDX-License-Identifier: AGPL-3.0-only
import { createContext } from 'svelte';
import type { Schemas } from '#lib/api/client.ts';

export const sections = {
  waiting: 'Needs review',
  held: 'Investigations',
  proposed: 'Awaiting second',
  answered: 'Reviewed',
} as const;

export type Filters = {
  section: keyof typeof sections;
  search: string;
  program: string;
  order: 'queue' | 'hours' | 'name';
};

export const [getFilters, setFilters] = createContext<Filters>();

export function matches(queue: Schemas['Queue'] | undefined, filters: Filters) {
  const query = filters.search.trim().toLowerCase();
  const items = (queue?.[filters.section] ?? []).filter((item) =>
    (!filters.program || item.program_slug === filters.program)
    && (!query || [item.maker, item.project_name, item.program, item.about].some((s) => s.toLowerCase().includes(query))));
  if (filters.order === 'hours') items.sort((a, b) => (b.counted_ms ?? b.total_ms) - (a.counted_ms ?? a.total_ms));
  if (filters.order === 'name') items.sort((a, b) => a.project_name.localeCompare(b.project_name));
  return items;
}
