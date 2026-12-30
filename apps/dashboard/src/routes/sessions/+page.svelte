<!-- SPDX-License-Identifier: AGPL-3.0-only
     Sessions, kept like a diary: a stream for each day on the same hours, and the session you press opens under its day.
     The longer record follows. -->
<script lang="ts">
  import { createQueries } from '@tanstack/svelte-query';
  import { MediaQuery } from 'svelte/reactivity';
  import { api, unwrap } from '#lib/api/client.ts';
  import Breakdown from '#lib/components/Breakdown.svelte';
  import DiaryDay from '#lib/components/DiaryDay.svelte';
  import RecentWeeks from '#lib/components/RecentWeeks.svelte';
  import SessionDetail from '#lib/components/SessionDetail.svelte';
  import WeekHead from '#lib/components/WeekHead.svelte';
  import { dayLong, duration, monthDay } from '#lib/format.ts';
  import { counts, isLit, keyOf, type Filter } from '#lib/session-list.ts';
  import { sessions, sharedHours, ticks, type Session } from '#lib/timeline.ts';
  import Problem from '#lib/ui/Problem.svelte';
  import Select from '#lib/ui/Select.svelte';
  import Skeleton from '#lib/ui/Skeleton.svelte';
  import { weekData } from '#lib/week-data.svelte.ts';
  import { chosen } from '#lib/week-state.svelte.ts';
  import { edgeParam } from '#lib/week.ts';

  const HOUR = 3_600_000;
  const data = weekData();
  const phone = new MediaQuery('(max-width: 47.99rem)');

  // The days shown, newest first: the chosen one, else the week up to today.
  let older = $state(0);
  $effect(() => { void data.dates[0].getTime(); older = 0; });
  const lastDay = $derived(Math.max(0, data.dates.length - 2 - older));
  const shownDays = $derived.by(() => {
    if (data.period) return Array.from({ length: Math.min(lastDay + 1, 7) }, (_, i) => lastDay - i);
    if (chosen.day >= 0) return [chosen.day];
    const last = chosen.week === 0 ? (new Date().getDay() + 6) % 7 : 6;
    return Array.from({ length: last + 1 }, (_, i) => last - i);
  });
  const timelines = createQueries(() => ({
    queries: shownDays.map((i) => {
      const edges = edgeParam([data.dates[i], data.dates[i + 1]]);
      return {
        queryKey: ['overview', 'timeline', edges],
        queryFn: () => unwrap(api.GET('/api/v1/timeline', { params: { query: { edges } } })),
        // Only today still grows.
        refetchInterval: data.dates[i + 1].getTime() > Date.now() ? 60_000 : (false as const),
      };
    }),
  }));
  const loaded = $derived(timelines.length > 0 && timelines.every((q) => q.data));
  const timelineError = $derived(timelines.find((q) => q.error)?.error ?? null);
  const days = $derived(
    shownDays.map((i, n) => {
      const segments = timelines[n]?.data?.segments ?? [];
      const [from, to] = [data.dates[i].getTime(), data.dates[i + 1].getTime()];
      // Read the clock again whenever new data arrives, so the two of them move with it.
      const now = (timelines[n]?.dataUpdatedAt, Date.now());
      return { date: data.dates[i], from, to, segments, sessions: sessions(segments), now: now >= from && now < to ? now : null };
    }),
  );
  const all = $derived(days.flatMap((d) => d.sessions));

  const hours = $derived.by((): [number, number] => {
    const [start, end] = sharedHours(days);
    const today = days.find((d) => d.now !== null);
    // Whatever the hour, now is on the page.
    return today ? [Math.min(start, Math.floor((today.now! - today.from) / HOUR) * HOUR), Math.max(end, Math.ceil((today.now! - today.from) / HOUR) * HOUR)] : [start, end];
  });
  const hourName = new Intl.DateTimeFormat(undefined, { hour: 'numeric', timeZone: 'UTC' });

  let filter = $state<Filter>('all');
  let project = $state('all');
  const FILTERS: { value: Filter; label: string }[] = [
    { value: 'all', label: 'All' },
    { value: 'agent', label: 'In tandem' },
    { value: 'you', label: 'Just you' },
    { value: 'alone', label: 'Agent alone' },
  ];
  const name = (id: string) => data.names.get(id) ?? 'Project';
  const projects = $derived([...new Set(all.map((s) => s.project))].map((id) => ({ value: id, label: name(id) })).sort((a, b) => a.label.localeCompare(b.label)));
  // A project that isn't in the days shown can't be the one picked.
  const only = $derived(projects.some((p) => p.value === project) ? project : 'all');
  const tally = $derived(counts(all.filter((s) => isLit(s, 'all', only))));
  const lit = (s: Session) => isLit(s, filter, only);

  let open = $state<string | null>(null);

  const dayName = (date: Date) => {
    const today = new Date();
    const yesterday = new Date(today.getFullYear(), today.getMonth(), today.getDate() - 1);
    if (date.toDateString() === today.toDateString()) return 'Today';
    if (date.toDateString() === yesterday.toDateString()) return 'Yesterday';
    return dayLong.format(date).split(',')[0];
  };

  const pageDates = $derived(data.period ? data.dates.slice(Math.max(0,lastDay-6),lastDay+2) : data.dates);
  const edges = $derived(edgeParam(pageDates));
</script>

<svelte:head><title>Sessions · Tandem</title></svelte:head>

<main class="view diary-page" id="main" tabindex="-1">
  <WeekHead title="Sessions" dates={data.dates}>
    {#if loaded && all.length}<span>{duration(all.reduce((sum, s) => sum + s.counted, 0))} counted in {all.length} {all.length === 1 ? 'session' : 'sessions'}</span>{/if}
    {#if chosen.day >= 0}<button type="button" class="pill pill--small" onclick={() => (chosen.day = -1)}>Show the whole week</button>{/if}
  </WeekHead>

  {#if data.period}
    <div class="actions">
      <button class="pill" disabled={lastDay < 7} onclick={() => (older += 7)}>Earlier</button>
      <span>{dayLong.format(pageDates[0])} to {dayLong.format(pageDates[pageDates.length - 2])}</span>
      <button class="pill" disabled={!older} onclick={() => (older -= 7)}>Newer</button>
    </div>
  {/if}
  <Problem error={data.overview.error} retry={data.overview.refetch} />
  <Problem error={data.projects.error} retry={() => data.projects.refetch()} />
  <Problem error={timelineError} retry={() => {
    for (const timeline of timelines) if (timeline.error) void timeline.refetch();
  }} />

  <section class="diary" aria-label="Days">
    <div class="diary-bar">
      <div class="session-filters" role="group" aria-label="Show sessions">
        {#each FILTERS as f (f.value)}
          <button type="button" class="session-filter" aria-pressed={filter === f.value} onclick={() => (filter = f.value)}>
            {f.label} <span>{tally[f.value]}</span>
          </button>
        {/each}
      </div>
      {#if projects.length > 1}
        <Select label="Project" value={only} options={[{ value: 'all', label: 'All projects' }, ...projects]} onchange={(id) => (project = id)} />
      {/if}
    </div>
    {#if !loaded && !timelineError}
      <Skeleton height="24rem" />
    {:else}
      <div class="ruler" aria-hidden="true"><div class="hours">
        {#each ticks(hours, phone.current ? 4 : 8) as at (at)}<span class:is-end={at === hours[1]} style:left="{((at - hours[0]) / (hours[1] - hours[0])) * 100}%">{hourName.format(at)}</span>{/each}
      </div></div>
      {#if !all.length}
        <p class="empty">{chosen.day >= 0 ? 'Nothing recorded on this day.' : 'Nothing recorded in this range.'}</p>
      {:else if !all.some(lit)}
        <p class="empty">No sessions like that here.</p>
      {/if}
      {#each days as day, n (day.from)}
        {@const title = dayName(day.date)}
        <DiaryDay {title} date={monthDay.format(day.date)} view={[day.from + hours[0], day.from + hours[1]]} sessions={day.sessions} segments={day.segments} now={day.now} names={data.names} {lit} {open} onpick={(key) => (open = open === key ? null : key)}>
          {#snippet children(session)}
            {@const timeline = timelines[n]?.data}
            {#if timeline}
              {#key keyOf(session) + timeline.revision}
                <SessionDetail {session} {timeline} project={name(session.project)} onclose={() => (open = null)} />
              {/key}
            {/if}
          {/snippet}
        </DiaryDay>
      {/each}
    {/if}
  </section>

  <RecentWeeks />

  <Breakdown dates={pageDates} selected={chosen.day} />
</main>
