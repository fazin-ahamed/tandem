<!-- SPDX-License-Identifier: AGPL-3.0-only
     Sessions: when you sat down, on which project, and who was working. A sitting is picked to see its split and what
     the agents in that time reported. The problems worked through and the longer record follow. -->
<script lang="ts">
  import { createQueries, createQuery } from '@tanstack/svelte-query';
  import { MediaQuery } from 'svelte/reactivity';
  import { agentRows } from '#lib/agents.ts';
  import { api, unwrap } from '#lib/api/client.ts';
  import Mark from '#lib/components/Mark.svelte';
  import Meter, { type Zone } from '#lib/components/Meter.svelte';
  import Breakdown from '#lib/components/Breakdown.svelte';
  import DaySquares from '#lib/components/DaySquares.svelte';
  import DayTimeline from '#lib/components/DayTimeline.svelte';
  import ProblemLoops from '#lib/components/ProblemLoops.svelte';
  import SessionReceipt from '#lib/components/SessionReceipt.svelte';
  import RecentWeeks from '#lib/components/RecentWeeks.svelte';
  import WeekHead from '#lib/components/WeekHead.svelte';
  import { clockTime, dayLong, duration } from '#lib/format.ts';
  import { counts, groupByDay, keyOf, kind, kindWord, pickVisibleSession, sessionActivity, type Filter } from '#lib/session-list.ts';
  import { sessions, type Session } from '#lib/timeline.ts';
  import Problem from '#lib/ui/Problem.svelte';
  import Skeleton from '#lib/ui/Skeleton.svelte';
  import { weekData } from '#lib/week-data.svelte.ts';
  import { chosen } from '#lib/week-state.svelte.ts';
  import { edgeParam } from '#lib/week.ts';

  const data = weekData();
  // Same breakpoint as the Sessions layout in app.css. Mount only the chart the person can see.
  const phone = new MediaQuery('(max-width: 47.99rem)');

  // The days the list reads: the chosen one, else the week up to today.
  let older = $state(0);
  $effect(() => { void data.dates[0].getTime(); older = 0; });
  const lastDay = $derived(Math.max(0,data.dates.length-2-older));
  const shownDays = $derived.by(() => {
    if (data.period) return Array.from({length:Math.min(lastDay+1,7)},(_,i)=>lastDay-i);
    if (chosen.day >= 0) return [chosen.day];
    const last = chosen.week === 0 ? (new Date().getDay() + 6) % 7 : 6;
    return Array.from({ length: last + 1 }, (_, i) => i);
  });
  // One cache key per day, shared by the list and the selected chart.
  function dayQuery(i: number) {
    const edges = edgeParam([data.dates[i], data.dates[i + 1]]);
    return {
      queryKey: ['overview', 'timeline', edges],
      queryFn: () => unwrap(api.GET('/api/v1/timeline', { params: { query: { edges } } })),
    };
  }
  const timelines = createQueries(() => ({ queries: shownDays.map(dayQuery) }));
  const loaded = $derived(timelines.length > 0 && timelines.every((q) => q.data));
  const timelineError = $derived(timelines.find((q) => q.error)?.error ?? null);
  const perDay = $derived(shownDays.map((i, n) => ({ date: data.dates[i], sessions: sessions(timelines[n]?.data?.segments ?? []) })));
  const all = $derived(perDay.flatMap((d) => d.sessions));

  let filter = $state<Filter>('all');
  const tally = $derived(counts(all));
  const groups = $derived(groupByDay(perDay, filter));
  const filters: { value: Filter; label: string }[] = [
    { value: 'all', label: 'All' },
    { value: 'agent', label: 'Counted + agent' },
    { value: 'you', label: 'You only' },
    { value: 'alone', label: 'Agent alone' },
  ];

  let picked = $state<string | null>(null);
  const selected = $derived(pickVisibleSession(groups, picked));
  // The timeline draws the selected sitting's day.
  const selectedDay = $derived.by(() => {
    if (!selected) return data.period ? lastDay : data.timelineDay;
    const i = data.dates.findIndex((d, n) => n < data.dates.length-1 && selected.start >= d.getTime() && selected.start < data.dates[n + 1].getTime());
    return i < 0 ? data.timelineDay : i;
  });

  // Use the exact response that supplied the selected sitting, including its revision.
  const selectedTimeline = $derived(timelines[shownDays.indexOf(selectedDay)]?.data);

  // A resize swaps the chart, not its observer, polling interval, error state or cached data.
  const chart = createQuery(() => ({ ...dayQuery(selectedDay), refetchInterval: 60_000 }));

  // What the agents reported during the selected sitting. It covers every project in that time, and says so.
  const span = $derived(selected ? { from: new Date(selected.start).toISOString(), to: new Date(Math.max(selected.end, selected.start + 1000)).toISOString() } : null);
  const during = createQuery(() => ({
    queryKey: ['breakdown', 'session', span?.from, span?.to],
    queryFn: () => unwrap(api.GET('/api/v1/breakdown', { params: { query: span! } })),
    enabled: span !== null && selected !== null && kind(selected) !== 'you',
  }));
  const agents = $derived(during.data ? agentRows(during.data) : []);
  const model = $derived(during.data?.agent.dimensions.find((d) => d.name === 'model')?.parts.find((p) => p.state === 'reported')?.value);
  const compact = new Intl.NumberFormat('en', { notation: 'compact', maximumFractionDigits: 1 });
  const figure = (n: number | null | undefined) => (n == null ? '–' : compact.format(n));

  // Every row's bar is measured against the longest sitting listed.
  const longest = $derived(Math.max(1, ...all.map((s) => s.counted + s.alone)));
  const zonesOf = (s: Session): Zone[] => [
    { kind: 'you', value: s.counted - s.withAgent },
    { kind: 'with', value: s.withAgent },
    { kind: 'alone', value: s.alone },
  ];

  const name = (s: Session) => data.names.get(s.project) ?? 'Project';
  const dayName = (date: Date) => {
    const today = new Date();
    const yesterday = new Date(today.getFullYear(), today.getMonth(), today.getDate() - 1);
    if (date.toDateString() === today.toDateString()) return 'Today';
    if (date.toDateString() === yesterday.toDateString()) return 'Yesterday';
    return dayLong.format(date);
  };
  const range = (s: Session) => `${clockTime.format(s.start)} to ${clockTime.format(s.end)}`;

  const pageDates = $derived(data.period ? data.dates.slice(Math.max(0,lastDay-6),lastDay+2) : data.dates);
  const edges = $derived(edgeParam(pageDates));
  const problems = createQuery(() => ({
    queryKey: ['overview', 'problems', edges],
    queryFn: () => unwrap(api.GET('/api/v1/problem-loops', { params: { query: { edges } } })),
    refetchInterval: 60_000,
  }));
  const loops = $derived.by(() => {
    const found = problems.data?.loops ?? [];
    if (chosen.day < 0) return found;
    const [from, to] = [data.dates[chosen.day].getTime(), data.dates[chosen.day + 1].getTime()];
    return found.filter((loop) => loop.end_ms >= from && loop.start_ms < to);
  });
</script>

<svelte:head><title>Sessions · Tandem</title></svelte:head>

<!-- On a phone the picked sitting opens in place of the side panel. -->
{#snippet inline(session: Session)}
  <div class="session-inline">
    <Meter zones={zonesOf(session)} of={session.counted + session.alone} />
    <p class="inline-split">
      {#if session.counted}<span><i class="swatch"></i>Just you <b>{duration(Math.max(0, session.counted - session.withAgent))}</b></span>{/if}
      {#if session.withAgent}<span><i class="swatch swatch--tandem"></i>With your agent <b>{duration(session.withAgent)}</b></span>{/if}
      {#if session.alone}<span><i class="swatch swatch--solo"></i>Alone <b>{duration(session.alone)}</b></span>{/if}
    </p>
    {#if kind(session) !== 'you' && during.data}
      <dl class="inline-tiles">
        <div><dt>Model</dt><dd>{model ?? 'Not reported'}</dd></div>
        <div><dt>Tokens</dt><dd>{figure(during.data.produced.input_tokens)} · {figure(during.data.produced.output_tokens)}</dd></div>
        <div><dt>Runs</dt><dd>{during.data.produced.runs_ended}</dd></div>
      </dl>
      <p class="rule">Agent figures cover every project in this time.</p>
    {/if}
    <a class="pill" href="#receipt">Explain this sitting</a>
    <a class="pill pill--primary inline-open" href="/projects/{session.project}">Open {name(session)}</a>
  </div>
{/snippet}

<main class="view" id="main" tabindex="-1">
  <WeekHead title="Sessions" dates={data.dates}>
    {#if chosen.day >= 0}<button type="button" class="pill pill--small" onclick={() => (chosen.day = -1)}>Show the whole week</button>{/if}
  </WeekHead>

  {#if data.period}
    <div class="actions">
      <button class="pill" disabled={lastDay<7} onclick={()=>older+=7}>Earlier</button>
      <span>{dayLong.format(pageDates[0])} to {dayLong.format(pageDates[pageDates.length-2])}</span>
      <button class="pill" disabled={!older} onclick={()=>older-=7}>Newer</button>
    </div>
  {/if}
  <Problem error={data.overview.error} retry={data.overview.refetch} />
  <Problem error={data.projects.error} retry={() => data.projects.refetch()} />
  <Problem error={timelineError} retry={() => {
    for (const timeline of timelines) if (timeline.error) void timeline.refetch();
  }} />

  <div class="layout sessions-layout">
    <div class="col-main">
      {#if phone.current}
        <DaySquares from={data.dates[selectedDay]} to={data.dates[selectedDay + 1]} timeline={chart} />
      {:else}
        <DayTimeline from={data.dates[selectedDay]} to={data.dates[selectedDay + 1]} names={data.names} timeline={chart} />
      {/if}

      <section class="card session-list" aria-labelledby="sessions-title">
        <div class="card-head">
          <h2 id="sessions-title">Sittings</h2>
          <div class="session-filters" role="group" aria-label="Show sittings">
            {#each filters as f (f.value)}
              <button type="button" class="session-filter" aria-pressed={filter === f.value} onclick={() => (filter = f.value)}>
                {f.label} <span>{tally[f.value]}</span>
              </button>
            {/each}
          </div>
        </div>
        {#if !loaded && !timelineError}
          <Skeleton height="8rem" />
        {:else if groups.length}
          {#each groups as group (group.date.getTime())}
            <section class="session-day" aria-label={dayName(group.date)}>
              <h3>{dayName(group.date)}<span>{group.counted ? `${duration(group.counted)} counted${filter === 'all' ? '' : ' that day'}` : "Nothing counted"}</span></h3>
              <ul>
                {#each group.sessions as session (keyOf(session))}
                  <li class:is-selected={selected === session}>
                    <button type="button" class="session-row" aria-pressed={selected === session} onclick={() => (picked = keyOf(session))}>
                      <Mark you={session.counted > 0} agent={session.withAgent > 0 || !session.counted} />
                      <span class="session-what">
                        <strong>{name(session)}</strong>
                        <small>{range(session)}<span class="sr-only">, {session.alone && session.counted ? `${duration(session.alone)} agent alone, not counted` : sessionActivity(session)}</span></small>
                      </span>
                      <Meter zones={zonesOf(session)} of={longest} />
                      <span class="session-time" class:is-quiet={kind(session) === 'alone'}>{duration(session.counted || session.alone)}<small aria-hidden="true">{kindWord(session)}</small></span>
                    </button>
                    {#if selected === session}{@render inline(session)}{/if}
                  </li>
                {/each}
              </ul>
            </section>
          {/each}
        {:else}
          <p class="empty">{all.length ? 'No sittings of this kind.' : chosen.day >= 0 ? 'Nothing recorded on this day.' : 'Nothing recorded in this range.'}</p>
        {/if}
      </section>
    </div>

    <div class="col-side">
      {#if selected}
        <section class="card panel session-detail" aria-labelledby="detail-title">
          <p class="rule">Selected sitting</p>
          <h2 id="detail-title"><a href="/projects/{selected.project}">{name(selected)}</a></h2>
          <p class="rule">{dayName(new Date(selected.start))}, {range(selected)}</p>
          <a class="pill" href="#receipt">Explain this sitting</a>
          <div class="detail-total">
            <span>{kind(selected) === 'alone' ? 'Agent alone, not counted' : 'Counted'}</span>
            <strong>{duration(selected.counted || selected.alone)}</strong>
          </div>
          <Meter zones={zonesOf(selected)} of={selected.counted + selected.alone} />
          <dl class="figures">
            <div><dt><i class="swatch"></i>Just you</dt><dd>{duration(Math.max(0, selected.counted - selected.withAgent))}</dd></div>
            <div><dt><i class="swatch swatch--tandem"></i>With your agent</dt><dd>{selected.withAgent ? duration(selected.withAgent) : 'None'}</dd></div>
            <div><dt><i class="swatch swatch--solo"></i>Agent alone</dt><dd>{selected.alone ? duration(selected.alone) : 'None'}</dd></div>
          </dl>
          {#if kind(selected) !== 'you'}
            <h3 class="detail-head">In this time</h3>
            {#if during.data}
              <dl class="figures">
                {#each agents as agent (agent.id)}
                  <div><dt>{agent.name}</dt><dd>{duration(agent.ran)}</dd></div>
                {/each}
                <div><dt>Model</dt><dd>{model ?? 'Not reported'}</dd></div>
                <div><dt>Tokens in · out</dt><dd>{figure(during.data.produced.input_tokens)} · {figure(during.data.produced.output_tokens)}</dd></div>
                <div><dt>Lines</dt><dd>{during.data.produced.agent_lines_added == null ? 'Not reported' : `+${figure(during.data.produced.agent_lines_added)} −${figure(during.data.produced.agent_lines_removed)}`}</dd></div>
                <div><dt>Agent runs ended</dt><dd>{during.data.produced.runs_ended}</dd></div>
              </dl>
              <p class="rule">Agent figures cover every project in this time.</p>
            {:else if during.error}
              <Problem error={during.error} retry={() => during.refetch()} />
            {:else}
              <Skeleton height="6rem" />
            {/if}
          {/if}
        </section>
      {/if}
    </div>
  </div>

  {#if selected && selectedTimeline}
    {#key keyOf(selected) + selectedTimeline.revision}
      <SessionReceipt session={selected} timeline={selectedTimeline} project={name(selected)} />
    {/key}
  {/if}

  {#if problems.data}
    <ProblemLoops {loops} seconds={chosen.day < 0 ? problems.data.your_seconds : null} names={data.names} />
  {:else if problems.error}
    <Problem error={problems.error} retry={() => problems.refetch()} />
  {/if}

  <Breakdown dates={pageDates} selected={chosen.day} />
  <RecentWeeks />

  <details class="card privacy">
    <summary>Privacy &amp; tracking</summary>
    <p>Tandem syncs activity metadata such as times, event types and project names, not file contents, prompt text or keystrokes.</p>
    <p>Repository links can sync even for private repos. A WakaTime plugin connected directly to the server sends file paths, which the server discards after reading them.</p>
    <p><a href="https://github.com/fazin-ahamed/tandem/blob/main/PRIVACY.md">Read what Tandem collects and how to turn it off</a>.</p>
    <p>Counted time comes from your own activity and short, bounded estimates. Agent activity without observed human overlap is shown separately.</p>
    <p>Detailed events are deleted after about a month. Your totals stay.</p>
  </details>
</main>
