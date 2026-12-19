<!-- SPDX-License-Identifier: AGPL-3.0-only
     Overview: the week's counted time, its trend, and where it went. -->
<script lang="ts">
  import ResearchInvite from '#lib/components/ResearchInvite.svelte';
  import { createQuery } from '@tanstack/svelte-query';
  import { api, unwrap } from '#lib/api/client.ts';
  import CountedBy from '#lib/components/CountedBy.svelte';
  import DayTimeline from '#lib/components/DayTimeline.svelte';
  import TandemBike from '#lib/components/TandemBike.svelte';
  import TopProjects from '#lib/components/TopProjects.svelte';
  import WeekChart from '#lib/components/WeekChart.svelte';
  import WeekHead from '#lib/components/WeekHead.svelte';
  import { dayLong, duration, sourceName, when } from '#lib/format.ts';
  import Problem from '#lib/ui/Problem.svelte';
  import { weekData } from '#lib/week-data.svelte.ts';
  import { chosen } from '#lib/week-state.svelte.ts';
  import { edgeParam } from '#lib/week.ts';

  const data = weekData();
  const { overview, projects } = data;

  const loading = $derived(!data.view);
  const empty = { counted: 0, withAgent: 0, alone: 0, direct: 0, inferred: 0 };
  const shown = $derived.by(() => {
    const days = data.view?.days ?? Array(7).fill(empty);
    const picked = chosen.day < 0 ? days : [days[chosen.day]];
    return picked.reduce(
      (sum, d) => ({
        counted: sum.counted + d.counted,
        withAgent: sum.withAgent + d.withAgent,
        alone: sum.alone + d.alone,
        direct: sum.direct + d.direct,
        inferred: sum.inferred + d.inferred,
      }),
      { ...empty },
    );
  });
  // The clock is its own input: nothing else changes when a computer simply goes quiet.
  let now = $state(Date.now());
  $effect(() => {
    const tick = setInterval(() => (now = Date.now()), 30_000);
    return () => clearInterval(tick);
  });
  const live = $derived(overview.data?.last_activity_at ? now - Date.parse(overview.data.last_activity_at) < 10 * 60_000 : false);
  const tools = $derived([...new Set((overview.data?.sources ?? []).map((s) => sourceName(s.source_id)))]);
  const never = $derived(Boolean(overview.data && !overview.data.last_activity_at));

  // What was worked on last today, from the same read the timeline draws.
  const today = $derived(chosen.week === 0 ? edgeParam([data.dates[data.timelineDay], data.dates[data.timelineDay + 1]]) : '');
  const timeline = createQuery(() => ({
    queryKey: ['overview', 'timeline', today],
    queryFn: () => unwrap(api.GET('/api/v1/timeline', { params: { query: { edges: today } } })),
    enabled: chosen.week === 0 && chosen.day < 0,
  }));
  const latest = $derived.by(() => {
    const segments = chosen.week === 0 && chosen.day < 0 ? (timeline.data?.segments ?? []) : [];
    const last = segments.reduce<(typeof segments)[number] | null>((a, b) => (!a || b.end_ms > a.end_ms ? b : a), null);
    return last ? data.names.get(last.project_id) : undefined;
  });
  // Like for like: this week is compared with last week up to the same day.
  const compared = $derived.by(() => {
    if (!data.view) return null;
    const through = chosen.week === 0 ? (new Date(now).getDay() + 6) % 7 : 6;
    const before = chosen.day >= 0 ? data.view.previous[chosen.day] : data.view.previous.slice(0, through + 1).reduce((a, b) => a + b, 0);
    if (!before && !shown.counted) return null;
    const label = chosen.day >= 0 ? 'the same day a week before' : chosen.week === 0 && through < 6 ? 'last week by this day' : 'the week before';
    const change = shown.counted - before;
    return Math.abs(change) < 60 ? `Same as ${label}` : `${duration(Math.abs(change))} ${change > 0 ? 'more' : 'less'} than ${label}`;
  });
  // The third figure: today so far while this week is open on its own, otherwise the agent's time without you.
  const soFar = $derived(chosen.week === 0 && chosen.day < 0 && data.view ? data.view.days[data.timelineDay] : null);
  const kinds = $derived({ you: Math.max(0, shown.counted - shown.withAgent), withAgent: shown.withAgent, alone: shown.alone });
  const range = $derived(chosen.day >= 0 ? dayLong.format(data.dates[chosen.day]) : chosen.week === 0 ? 'This week' : 'Week total');
</script>

<svelte:head><title>Overview · Tandem</title></svelte:head>

<main class="view" id="main" tabindex="-1">
  <WeekHead title="Overview" dates={data.dates} nav={!never}>
    <p class="status" data-state={live ? 'on' : 'off'} aria-live="polite">
      {#if !overview.data}Loading{:else if live}Activity in the last few minutes{:else if never}No activity yet{:else}Last activity {when(overview.data.last_activity_at)}{/if}
    </p>
    {#if latest}<p>Latest project: <strong>{latest}</strong></p>{/if}
    {#if overview.data && !never}<p>{overview.data.provisional ? 'Updating your time' : `Counted as of ${when(overview.data.as_of)}`}</p>{/if}
    {#if tools.length}<p title={tools.join(', ')}>{tools.length > 3 ? `${tools.slice(0, 3).join(', ')} and ${tools.length - 3} more` : tools.join(', ')}</p>{/if}
  </WeekHead>

  <Problem error={overview.error ?? projects.error} retry={() => overview.refetch()} />

  {#if never}
    <section class="card welcome" aria-labelledby="welcome-title">
      <div>
        <h2 id="welcome-title">Nothing counted yet</h2>
        <p>Add this computer and your hours show up here a few minutes after you start working. Your agent has already taken the back seat.</p>
        <div class="actions">
          <a class="pill pill--primary" href="/setup">Add this computer</a>
          <a class="pill" href="/connections">Just use a WakaTime plugin</a>
        </div>
      </div>
      <TandemBike riders="agent" />
    </section>
  {:else}
    <section class="card strip" aria-label="Totals">
      <div class="strip-cell">
        <p class="strip-label">Counted time</p>
        <p class="strip-big">{loading ? '–' : duration(shown.counted)}</p>
        <p class="rule">{range}{#if compared}<span class="strip-change">{compared}</span>{/if}</p>
      </div>
      <div class="strip-cell">
        <p class="strip-label"><i class="swatch swatch--tandem"></i>With your agent</p>
        <p class="strip-big">{loading ? '–' : duration(shown.withAgent)}</p>
        <p class="rule">{shown.counted ? `${Math.round((shown.withAgent / shown.counted) * 100)}% of counted time` : 'Nothing counted yet'}</p>
      </div>
      {#if soFar}
        <div class="strip-cell">
          <p class="strip-label"><i class="swatch"></i>Today so far</p>
          <p class="strip-big">{duration(soFar.counted)}</p>
          <p class="rule">{soFar.withAgent ? `${duration(soFar.withAgent)} with your agent` : 'On your own so far'}</p>
        </div>
      {:else}
        <div class="strip-cell">
          <p class="strip-label"><i class="swatch swatch--solo"></i>Agent without you</p>
          <p class="strip-big">{loading ? '–' : duration(shown.alone)}</p>
          <p class="rule">Recorded, not counted</p>
        </div>
      {/if}
    </section>

    <div class="layout overview">
      <div class="col-main">
        <WeekChart days={data.view?.days ?? Array(7).fill(empty)} dates={data.dates} {loading} bind:selected={chosen.day} />
        <DayTimeline from={data.dates[data.timelineDay]} to={data.dates[data.timelineDay + 1]} names={data.names} />
      </div>
      <div class="col-side">
        <section class="card panel" aria-labelledby="kinds-title">
          <div class="card-head">
            <h2 id="kinds-title">Time by kind</h2>
            <span class="rule">{range}</span>
          </div>
          <div class="kind-bar" aria-hidden="true">
            <i class="is-you" style:flex-grow={kinds.you}></i>
            <i class="is-tandem" style:flex-grow={kinds.withAgent}></i>
            <i class="is-solo" style:flex-grow={kinds.alone}></i>
          </div>
          <dl class="figures">
            <div><dt><i class="swatch"></i>Your time</dt><dd>{loading ? '–' : duration(kinds.you)}</dd></div>
            <div><dt><i class="swatch swatch--tandem"></i>With your agent</dt><dd>{loading ? '–' : duration(kinds.withAgent)}</dd></div>
            <div><dt><i class="swatch swatch--inferred"></i>Estimated, not typed</dt><dd>{loading ? '–' : duration(shown.inferred)}</dd></div>
            <div><dt><i class="swatch swatch--solo"></i>Agent without you</dt><dd>{loading ? '–' : duration(kinds.alone)}</dd></div>
          </dl>
          {#if shown.alone}<p class="rule">Agent time without you is recorded, but it isn’t part of your counted time.</p>{/if}
        </section>
        <section class="card panel" aria-labelledby="top-projects">
          <div class="card-head">
            <h2 id="top-projects">Projects</h2>
            <div class="card-actions">
              {#if chosen.day >= 0}<button type="button" class="pill pill--small" onclick={() => (chosen.day = -1)}>Show week</button>{/if}
              <a class="pill pill--small" href="/projects{chosen.query}">All projects</a>
            </div>
          </div>
          <TopProjects rows={data.rows} selected={chosen.day} />
        </section>
        <CountedBy from={data.dates[chosen.day < 0 ? 0 : chosen.day]} to={data.dates[chosen.day < 0 ? 7 : chosen.day + 1]} />
      </div>
    </div>

    <ResearchInvite />
  {/if}
</main>
