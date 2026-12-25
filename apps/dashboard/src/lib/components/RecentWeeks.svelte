<!-- SPDX-License-Identifier: AGPL-3.0-only
     Counted time for the last eight weeks, one cell a day, so a habit shows that a single week can't. -->
<script lang="ts">
  import { createQuery } from '@tanstack/svelte-query';
  import { api, unwrap } from '#lib/api/client.ts';
  import { duration, monthDay, weekdayShort } from '#lib/format.ts';
  import Heatmap from '#lib/ui/charts/Heatmap.svelte';
  import Problem from '#lib/ui/Problem.svelte';
  import Skeleton from '#lib/ui/Skeleton.svelte';
  import { edgeParam, recentEdges, streak } from '#lib/week.ts';

  const WEEKS = 8;
  const dates = recentEdges(WEEKS);
  const edges = edgeParam(dates);
  const recent = createQuery(() => ({
    queryKey: ['overview', edges],
    queryFn: () => unwrap(api.GET('/api/v1/overview', { params: { query: { edges, include_delegated: false } } })),
  }));

  const weeks = Array.from({ length: WEEKS }, (_, w) => monthDay.format(dates[w * 7]));
  const weekdays = dates.slice(0, 7).map((d) => weekdayShort.format(d));
  const values = $derived.by(() => {
    const grid = weekdays.map(() => weeks.map(() => 0));
    for (const day of recent.data?.days ?? []) grid[day.day % 7][Math.floor(day.day / 7)] += day.seconds;
    return grid;
  });
  const today = (WEEKS - 1) * 7 + ((new Date().getDay() + 6) % 7);
  const run = $derived.by(() => {
    const seconds = Array<number>(WEEKS * 7).fill(0);
    for (const day of recent.data?.days ?? []) seconds[day.day] += day.seconds;
    return streak(seconds, today);
  });
</script>

<section class="card panel recent-weeks" aria-labelledby="recent-weeks">
  <div class="card-head">
    <h2 id="recent-weeks">Last eight weeks</h2>
    <!-- A run that reaches back past the first day shown may be longer than what is read here. -->
    {#if run > 1}<p><strong>{run}{run === today + 1 ? '+' : ''} days</strong> in a row</p>{/if}
  </div>
  <Problem error={recent.error} retry={() => recent.refetch()} />
  {#if recent.data}
    <Heatmap
      rowLabels={weekdays}
      columnLabels={recent.data.days.length ? weeks : []}
      {values}
      label="Counted time by day"
      format={duration}
    />
  {:else if !recent.error}
    <Skeleton height="12rem" />
  {/if}
</section>
