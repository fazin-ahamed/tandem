<!-- SPDX-License-Identifier: AGPL-3.0-only
     Activity: one day on a clock, the problems worked through, and the longer record. -->
<script lang="ts">
  import { createQuery } from '@tanstack/svelte-query';
  import { api, unwrap } from '#lib/api/client.ts';
  import Breakdown from '#lib/components/Breakdown.svelte';
  import DayTimeline from '#lib/components/DayTimeline.svelte';
  import ProblemLoops from '#lib/components/ProblemLoops.svelte';
  import RecentWeeks from '#lib/components/RecentWeeks.svelte';
  import Sessions from '#lib/components/Sessions.svelte';
  import WeekHead from '#lib/components/WeekHead.svelte';
  import { dayLong, weekdayShort } from '#lib/format.ts';
  import Problem from '#lib/ui/Problem.svelte';
  import { weekData } from '#lib/week-data.svelte.ts';
  import { chosen } from '#lib/week-state.svelte.ts';
  import { edgeParam } from '#lib/week.ts';

  const data = weekData();
  const edges = $derived(edgeParam(data.dates));
  const problems = createQuery(() => ({
    queryKey: ['overview', 'problems', edges],
    queryFn: () => unwrap(api.GET('/api/v1/problem-loops', { params: { query: { edges } } })),
    refetchInterval: 60_000,
  }));
  // The week's loops, or only those that ran on the chosen day.
  const loops = $derived.by(() => {
    const found = problems.data?.loops ?? [];
    if (chosen.day < 0) return found;
    const [from, to] = [data.dates[chosen.day].getTime(), data.dates[chosen.day + 1].getTime()];
    return found.filter((loop) => loop.end_ms >= from && loop.start_ms < to);
  });
</script>

<svelte:head><title>Activity · Tandem</title></svelte:head>

<main class="view" id="main" tabindex="-1">
  <WeekHead title="Activity" dates={data.dates}>
    <p>{chosen.day < 0 ? 'The whole week' : dayLong.format(data.dates[chosen.day])}</p>
  </WeekHead>

  <div class="range-tabs day-tabs" role="group" aria-label="Filter by day">
    <button type="button" class="range-tab" aria-pressed={chosen.day < 0} onclick={() => (chosen.day = -1)}>Week</button>
    {#each data.dates.slice(0, 7) as date, i (i)}
      <button type="button" class="range-tab" aria-pressed={chosen.day === i} onclick={() => (chosen.day = i)} aria-label={dayLong.format(date)}>{weekdayShort.format(date)}</button>
    {/each}
  </div>

  <Problem error={data.overview.error ?? data.projects.error} retry={() => data.overview.refetch()} />
  <DayTimeline from={data.dates[data.timelineDay]} to={data.dates[data.timelineDay + 1]} names={data.names} />
  <Sessions from={data.dates[data.timelineDay]} to={data.dates[data.timelineDay + 1]} names={data.names} />

  {#if problems.data}
    <ProblemLoops {loops} seconds={chosen.day < 0 ? problems.data.your_seconds : null} names={data.names} />
  {:else if problems.error}
    <Problem error={problems.error} retry={() => problems.refetch()} />
  {/if}

  <Breakdown dates={data.dates} selected={chosen.day} />
  <RecentWeeks />

  <details class="card privacy">
    <summary>Privacy &amp; tracking</summary>
    <p>Tandem stores activity as times, types and project names. File contents, paths, prompts and keystrokes are never sent.</p>
    <p>Counted time comes from your own activity and short, bounded estimates. Your agent working without you is shown but not counted.</p>
    <p>Detailed events are deleted after about a month. Your totals stay.</p>
  </details>
</main>
