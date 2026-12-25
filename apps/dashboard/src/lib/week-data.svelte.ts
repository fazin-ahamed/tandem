// SPDX-License-Identifier: AGPL-3.0-only
// The chosen week's figures, read the same way by every page that shows them. Call it while a component is set up.
import { page } from '$app/state';
import { createQuery } from '@tanstack/svelte-query';
import { api, unwrap } from './api/client.ts';
import { countedSeconds, summarise } from './overview.ts';
import { projects as projectsQuery } from './queries.ts';
import { chosen } from './week-state.svelte.ts';
import { edgeParam, period, weekEdges } from './week.ts';

export function weekData() {
  const weekDates = $derived(weekEdges(chosen.week));
  // End the chart today for the current week, or on Sunday for a completed week.
  const fortnight = $derived.by(() => {
    const end = chosen.week === 0 ? new Date() : weekDates[6];
    return Array.from({ length: 15 }, (_, i) => new Date(end.getFullYear(), end.getMonth(), end.getDate() - 13 + i));
  });
  const weekStart = $derived(fortnight.findIndex(date => +date === +weekDates[0]));
  const edges = $derived(edgeParam(fortnight));
  // Said out loud: the library otherwise reports only fields already read, and the names are often first read after
  // the list has arrived, which left them empty.
  const projects = createQuery(() => ({ ...projectsQuery(), notifyOnChangeProps: ['data', 'error'] as const }));
  // Only All time needs a lookup to find the earliest retained activity.
  const requested = $derived(period(page.url.searchParams));
  let includeDelegated = $state(false);
  const weekly = createQuery(() => ({
    queryKey: ['overview', edges, includeDelegated && !requested],
    enabled: !requested || requested.key === 'all',
    queryFn: () => unwrap(api.GET('/api/v1/overview', { params: { query: { edges, include_delegated: includeDelegated && !requested } } })),
    refetchInterval: 60_000,
  }));
  const periodView = $derived(requested?.key === 'all' ? period(page.url.searchParams, weekly.data?.first_activity_at) : requested);
  const dates = $derived(periodView?.dates ?? weekDates);
  const ranged = createQuery(() => ({
    queryKey: ['overview','range', +dates[0], +dates[dates.length-1], includeDelegated],
    enabled: !!periodView && (periodView.key !== 'all' || !!weekly.data),
    queryFn: async ({ signal }) => {
      const selected = dates;
      const include_delegated = includeDelegated;
      const read = async (i: number) => {
        const batch = selected.slice(i, i + 63);
        const result = await unwrap(api.GET('/api/v1/overview', { signal, params: { query: { edges: edgeParam(batch), include_delegated } } }));
        if (result.activity?.length !== batch.length - 1) delete result.activity;
        return result;
      };
      const total = await read(0);
      for (let i=62; i<selected.length-1; i+=62) {
        const batch = await read(i);
        if (batch.revision !== total.revision) throw new Error('Activity changed. Refresh to load the latest totals.');
        if (total.activity && batch.activity) total.activity.push(...batch.activity);
        else delete total.activity;
        total.provisional ||= batch.provisional;
        total.days.push(...batch.days.map(row => ({ ...row, day: row.day + i })));
        const fresh = new Set(batch.sources.map(source => source.source_id));
        total.sources = [...batch.sources, ...total.sources.filter(source => !fresh.has(source.source_id))];
      }
      return total;
    },
    staleTime: 60_000,
    refetchInterval: dates.length <= 32 ? 60_000 : false,
  }));
  const overview = {
    get data(){ return periodView ? ranged.data : weekly.data; },
    get error(){ return !periodView ? weekly.error : (periodView.key === 'all' && weekly.error) || ranged.error; },
    refetch: () => periodView && (periodView.key !== 'all' || !weekly.error) ? ranged.refetch() : weekly.refetch(),
  };
  const view = $derived.by(() => {
    // Read both before testing either: the query library only reports changes to fields it saw being read.
    const week = overview.data;
    const list = projects.data;
    if (!week || !list) return null;
    if (periodView) return { ...summarise(week.days, list, dates.length-1, week.activity), previous: [] };
    const shifted = week.days.map((row) => ({ ...row, day: row.day - weekStart }));
    const previous = Array.from({ length: 7 }, (_, day) => week.days.filter((r) => r.day === weekStart - 7 + day).reduce((a, r) => a + countedSeconds(r), 0));
    return { ...summarise(shifted, list, 7, week.activity?.slice(weekStart)), previous };
  });
  const rows = $derived((view?.projects ?? []).filter((p) => p.counted.some(Boolean) || p.alone.some(Boolean)));
  const names = $derived(new Map((projects.data ?? []).map((p) => [p.id, p.name])));
  // The day the timeline draws: the chosen one, else today, else the last busy day of an earlier week.
  const timelineDay = $derived.by(() => {
    if (periodView) return dates.length-2;
    if (chosen.day >= 0) return chosen.day;
    if (chosen.week === 0) return (new Date().getDay() + 6) % 7;
    const last = view?.days.findLastIndex((d) => d.counted || d.alone) ?? -1;
    return last < 0 ? 6 : last;
  });

  return {
    get delegationRequested() { return includeDelegated; },
    requestDelegation() { includeDelegated = true; },
    get period(){ return periodView; },
    get chartDates() { return (periodView?.dates ?? fortnight).slice(0, -1); },
    get weekStart() { return periodView ? 0 : weekStart; },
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
