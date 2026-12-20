<!-- SPDX-License-Identifier: AGPL-3.0-only
     Overview: the week's counted time, the last fourteen days, what your agents' plans bought, and the latest sittings. -->
<script lang="ts">
  import { goto } from '$app/navigation';
  import { page } from '$app/state';
  import { createQuery } from '@tanstack/svelte-query';
  import { api, unwrap } from '#lib/api/client.ts';
  import AgentFuel from '#lib/components/AgentFuel.svelte';
  import FortnightChart from '#lib/components/FortnightChart.svelte';
  import Icon from '#lib/components/Icon.svelte';
  import RecentSessions from '#lib/components/RecentSessions.svelte';
  import ResearchInvite from '#lib/components/ResearchInvite.svelte';
  import TandemBike from '#lib/components/TandemBike.svelte';
  import TopProjects from '#lib/components/TopProjects.svelte';
  import WeekHead from '#lib/components/WeekHead.svelte';
  import { dayLong, duration } from '#lib/format.ts';
  import { sessions } from '#lib/timeline.ts';
  import Problem from '#lib/ui/Problem.svelte';
  import { weekData } from '#lib/week-data.svelte.ts';
  import { chosen } from '#lib/week-state.svelte.ts';
  import { edgeParam, selectionQuery, weekEdges, ymd } from '#lib/week.ts';

  const data = weekData();
  const { overview, projects } = data;

  const loading = $derived(!data.view);
  const never = $derived(Boolean(overview.data && !overview.data.first_activity_at && !overview.data.last_activity_at));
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

  // The overview read already holds the week before, so the fourteen columns cost nothing more.
  const fortnight = $derived.by(() => {
    if (data.period) return data.view?.days ?? data.dates.slice(1).map(()=>empty);
    const out = Array.from({ length: 14 }, () => ({ counted: 0, withAgent: 0, alone: 0 }));
    for (const row of overview.data?.days ?? []) {
      const day = out[row.day];
      if (!day) continue;
      day.counted += row.seconds;
      day.withAgent += row.with_agent_seconds;
      day.alone += row.agent_alone_seconds;
    }
    return out;
  });
  const fortnightDates = $derived(data.period ? data.dates.slice(0,-1) : [...weekEdges(chosen.week + 1).slice(0, 7), ...data.dates.slice(0, 7)]);
  function pick(i: number) {
    if (data.period) return goto('/dashboard?day='+ymd(data.dates[i]));
    if (i >= 7) chosen.day = chosen.day === i - 7 ? -1 : i - 7;
    else goto(page.url.pathname + selectionQuery({ week: chosen.week + 1, day: i }));
  }

  // Like for like: this week against last week up to the same day.
  const change = $derived.by(() => {
    if (!data.view || data.period) return null;
    const through = chosen.week === 0 ? (new Date().getDay() + 6) % 7 : 6;
    const before = chosen.day >= 0 ? data.view.previous[chosen.day] : data.view.previous.slice(0, through + 1).reduce((a, b) => a + b, 0);
    if (!before) return null;
    return Math.round(((shown.counted - before) / before) * 100);
  });
  const range = $derived(data.period?.label ?? (chosen.day >= 0 ? dayLong.format(data.dates[chosen.day]) : chosen.week === 0 ? 'this week' : 'that week'));

  // Today's sittings, from the read the recent list makes too.
  const todayEdges = edgeParam(weekEdges(0).slice((new Date().getDay() + 6) % 7, ((new Date().getDay() + 6) % 7) + 2));
  const today = createQuery(() => ({
    queryKey: ['overview', 'timeline', todayEdges],
    queryFn: () => unwrap(api.GET('/api/v1/timeline', { params: { query: { edges: todayEdges } } })),
    enabled: !data.period && chosen.week === 0 && chosen.day < 0,
  }));
  const soFar = $derived(!data.period && chosen.week === 0 && chosen.day < 0 && data.view ? data.view.days[data.timelineDay] : null);
  const sittings = $derived(sessions(today.data?.segments ?? []).filter((s) => s.counted).length);

  const kinds = $derived({ you: Math.max(0, shown.counted - shown.withAgent), withAgent: shown.withAgent, alone: shown.alone });

  // The shown week as a spreadsheet, made here from what's already on screen.
  function exportWeek() {
    const hours = (s: number) => (s / 3600).toFixed(2);
    const lines = [['date', 'project', 'counted_hours', 'with_agent_hours', 'agent_alone_hours'].join(',')];
    for (const row of overview.data?.days ?? []) {
      const day = row.day - (data.period ? 0 : 7);
      if (day < 0 || (chosen.day >= 0 && day !== chosen.day)) continue;
      const date = data.dates[day];
      const name = (data.names.get(row.project_id) ?? 'Unnamed project').replaceAll('"', '""');
      lines.push([ymd(date), `"${name}"`, hours(row.seconds), hours(row.with_agent_seconds), hours(row.agent_alone_seconds)].join(','));
    }
    const link = document.createElement('a');
    link.href = URL.createObjectURL(new Blob([lines.join('\n') + '\n'], { type: 'text/csv' }));
    link.download = `tandem-${ymd(data.dates[0])}.csv`;
    link.click();
    URL.revokeObjectURL(link.href);
  }
</script>

<svelte:head><title>Overview · Tandem</title></svelte:head>

<main class="view" id="main" tabindex="-1">
  <WeekHead compact title="Overview" dates={data.dates} nav={!never}>
    <p>Your coding time, and the share you spent building with agents.</p>
    {#snippet actions()}
      {#if !never}
        <button type="button" class="pill only-wide" onclick={exportWeek} disabled={!overview.data}><Icon name="download" size={16} />Export</button>
      {/if}
      <a class="pill pill--primary only-wide" href="/setup"><Icon name="plus" size={16} />Pair device</a>
    {/snippet}
  </WeekHead>

  <Problem error={overview.error ?? projects.error} retry={() => overview.refetch()} />

  {#if never}
    <section class="card welcome" aria-labelledby="welcome-title">
      <div>
        <h2 id="welcome-title">Nothing counted yet</h2>
        <p>Add this computer and your hours show up here a few minutes after you start working. Your agent has already taken the back seat.</p>
        <div class="actions">
          <a class="pill pill--primary" href="/setup">Add this computer</a>
          <a class="pill" href="/settings?section=devices">Use a WakaTime plugin</a>
        </div>
      </div>
      <TandemBike riders="agent" />
    </section>
  {:else}
    <section class="card strip stats" aria-label="Totals">
      <div class="strip-cell stat">
        <span class="stat-icon"><Icon name="clock" /></span>
        <div>
          <p class="strip-label">Coding time {range}</p>
          <p class="stat-line">
            <strong class="strip-big">{loading ? '–' : duration(shown.counted)}</strong>
            {#if change != null}<span class="stat-change" class:is-down={change < 0}>{change > 0 ? '+' : ''}{change}%</span> vs last week{/if}
          </p>
        </div>
      </div>
      <div class="strip-cell stat">
        <span class="stat-icon"><Icon name="pair" /></span>
        <div>
          <p class="strip-label">With your agents</p>
          <p class="stat-line">
            <strong class="strip-big">{loading ? '–' : duration(shown.withAgent)}</strong>
            {#if shown.counted}{Math.round((shown.withAgent / shown.counted) * 100)}%{/if}
          </p>
        </div>
      </div>
      {#if soFar}
        <div class="strip-cell stat">
          <span class="stat-icon"><Icon name="sunrise" /></span>
          <div>
            <p class="strip-label">Today so far</p>
            <p class="stat-line">
              <strong class="strip-big">{duration(soFar.counted)}</strong>
              {#if today.data}{sittings} {sittings === 1 ? 'session' : 'sessions'}{/if}
            </p>
          </div>
        </div>
      {:else}
        <div class="strip-cell stat">
          <span class="stat-icon"><Icon name="moon" /></span>
          <div>
            <p class="strip-label">Agent without you</p>
            <p class="stat-line"><strong class="strip-big">{loading ? '–' : duration(shown.alone)}</strong> not counted</p>
          </div>
        </div>
      {/if}
    </section>

    <div class="layout overview">
      <div class="col-main">
        <FortnightChart ranged={!!data.period} days={fortnight} dates={fortnightDates} selected={chosen.day < 0 ? -1 : chosen.day + 7} {loading} onpick={pick} />
        <RecentSessions dates={data.period?.dates} names={data.names} href="/sessions{chosen.query}" />
        <section class="card panel top-projects" aria-labelledby="top-projects">
          <div class="card-head">
            <h2 id="top-projects">Projects</h2>
            <a class="pill pill--small" href="/projects{chosen.query}">All projects</a>
          </div>
          <TopProjects rows={data.rows} selected={chosen.day} limit={4} />
        </section>
      </div>
      <div class="col-side">
        <AgentFuel />
        <section class="card panel kinds" aria-labelledby="kinds-title">
          <h2 id="kinds-title">Time by kind</h2>
          <div>
            <p class="rule">Counted {range}</p>
            <p class="big">{loading ? '–' : duration(shown.counted)}</p>
          </div>
          <div class="kind-bar" aria-hidden="true">
            <i class="is-you" style:flex-grow={kinds.you}></i>
            <i class="is-tandem" style:flex-grow={kinds.withAgent}></i>
            <i class="is-solo" style:flex-grow={kinds.alone}></i>
          </div>
          <dl class="figures">
            <div><dt><i class="swatch"></i>Your time</dt><dd>{loading ? '–' : duration(kinds.you)}</dd></div>
            <div><dt><i class="swatch swatch--tandem"></i>With your agent</dt><dd>{loading ? '–' : duration(kinds.withAgent)}</dd></div>
            <div><dt><i class="swatch swatch--inferred"></i>Estimated</dt><dd>{loading ? '–' : duration(shown.inferred)}</dd></div>
            <div class="is-apart"><dt><i class="swatch swatch--solo"></i>Agent alone, not counted</dt><dd class="is-quiet">{loading ? '–' : duration(kinds.alone)}</dd></div>
          </dl>
        </section>
      </div>
    </div>

    <ResearchInvite />
    <p class="rule"><a href="/settings?section=learning">Shared model</a> · See training progress and manage participation</p>
  {/if}
</main>
