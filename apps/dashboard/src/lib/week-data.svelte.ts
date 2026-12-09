// SPDX-License-Identifier: AGPL-3.0-only
// The chosen week's figures, read the same way by every page that shows them. Call it while a component is set up.
import { createQuery } from '@tanstack/svelte-query';
import { api, unwrap } from './api/client.ts';
import { summarise } from './overview.ts';
import { projects as projectsQuery } from './queries.ts';
import { chosen } from './week-state.svelte.ts';
import { edgeParam, weekEdges } from './week.ts';

export function weekData() {
  const dates = $derived(weekEdges(chosen.week));
  // The week before comes in the same read, so a comparison costs no second request.
  const edges = $derived(edgeParam([...weekEdges(chosen.week + 1).slice(0, 7), ...dates]));
  // Said out loud: the library otherwise reports only fields already read, and the names are often first read after
  // the list has arrived, which left them empty.
  const projects = createQuery(() => ({ ...projectsQuery(), notifyOnChangeProps: ['data', 'error'] as const }));
  const overview = createQuery(() => ({
    queryKey: ['overview', edges],
    queryFn: () => unwrap(api.GET('/api/v1/overview', { params: { query: { edges } } })),
    refetchInterval: 60_000,
  }));
  const view = $derived.by(() => {
    // Read both before testing either: the query library only reports changes to fields it saw being read.
    const week = overview.data;
    const list = projects.data;
    if (!week || !list) return null;
    const shifted = week.days.map((row) => ({ ...row, day: row.day - 7 }));
    const previous = Array.from({ length: 7 }, (_, day) => week.days.filter((r) => r.day === day).reduce((a, r) => a + r.seconds, 0));
    return { ...summarise(shifted, list), previous };
  });
  const rows = $derived((view?.projects ?? []).filter((p) => p.counted.some(Boolean) || p.alone.some(Boolean)));
  const names = $derived(new Map((projects.data ?? []).map((p) => [p.id, p.name])));
  // The day the timeline draws: the chosen one, else today, else the last busy day of an earlier week.
  const timelineDay = $derived.by(() => {
    if (chosen.day >= 0) return chosen.day;
    if (chosen.week === 0) return (new Date().getDay() + 6) % 7;
    const last = view?.days.findLastIndex((d) => d.counted || d.alone) ?? -1;
    return last < 0 ? 6 : last;
  });

  return {
    projects,
    overview,
    get dates() {
      return dates;
    },
    get view() {
      return view;
    },
    get rows() {
      return rows;
    },
    get names() {
      return names;
    },
    get timelineDay() {
      return timelineDay;
    },
  };
}
