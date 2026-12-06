<!-- SPDX-License-Identifier: AGPL-3.0-only
     My week: the recorder dashboard's layout, filled from your account. -->
<script lang="ts">
  import { createQuery } from '@tanstack/svelte-query';
  import { api, unwrap } from '#lib/api/client.ts';
  import Breakdown from '#lib/components/Breakdown.svelte';
  import DayTimeline from '#lib/components/DayTimeline.svelte';
  import ProblemLoops from '#lib/components/ProblemLoops.svelte';
  import ProjectGrid from '#lib/components/ProjectGrid.svelte';
  import RecentWeeks from '#lib/components/RecentWeeks.svelte';
  import TandemBike from '#lib/components/TandemBike.svelte';
  import WeekChart from '#lib/components/WeekChart.svelte';
  import { dayLong, duration, fullDay, greeting, monthDay, sourceName, when } from '#lib/format.ts';
  import { summarise } from '#lib/overview.ts';
  import { me, projects as projectsQuery } from '#lib/queries.ts';
  import Problem from '#lib/ui/Problem.svelte';
  import Skeleton from '#lib/ui/Skeleton.svelte';
  import Icon from '#lib/ui/icons/Icon.svelte';
  import { edgeParam, weekEdges } from '#lib/week.ts';

  let week = $state(0);
  let selected = $state(-1);
  const dates = $derived(weekEdges(week));
  const edges = $derived(edgeParam(dates));

  const projects = createQuery(projectsQuery);
  const member = createQuery(me);
  const overview = createQuery(() => ({
    queryKey: ['overview', edges],
    queryFn: () => unwrap(api.GET('/api/v1/overview', { params: { query: { edges } } })),
    refetchInterval: 60_000,
  }));

  const problems = createQuery(() => ({
    queryKey: ['overview', 'problems', edges],
    queryFn: () => unwrap(api.GET('/api/v1/problem-loops', { params: { query: { edges } } })),
    refetchInterval: 60_000,
  }));
  // The week's loops, or only those that ran on the chosen day.
  const loops = $derived.by(() => {
    const found = problems.data?.loops ?? [];
    if (selected < 0) return found;
    const [from, to] = [dates[selected].getTime(), dates[selected + 1].getTime()];
    return found.filter((loop) => loop.end_ms >= from && loop.start_ms < to);
  });

  const view = $derived.by(() => {
    // Read both before testing either: the query library only reports changes to fields it saw being read.
    const week = overview.data;
    const list = projects.data;
    return week && list ? summarise(week.days, list) : null;
  });
  const loading = $derived(!view);
  const empty = { counted: 0, withAgent: 0, alone: 0, direct: 0, inferred: 0 };
  const shown = $derived.by(() => {
    const days = view?.days ?? Array(7).fill(empty);
    const picked = selected < 0 ? days : [days[selected]];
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
  const rows = $derived((view?.projects ?? []).filter((p) => p.counted.some(Boolean) || p.alone.some(Boolean)));
  const split = $derived(
    rows
      .map((p) => ({ ...p, seconds: selected < 0 ? p.counted.reduce((a, b) => a + b, 0) : p.counted[selected] }))
      .filter((p) => p.seconds > 0),
  );
  const splitTotal = $derived(split.reduce((a, p) => a + p.seconds, 0));
  const live = $derived(
    overview.data?.last_activity_at
      ? Date.now() - new Date(overview.data.last_activity_at).getTime() < 10 * 60_000
      : false,
  );
  const never = $derived(Boolean(overview.data && !overview.data.last_activity_at));

  // The day the timeline draws: the chosen one, else today, else the last busy day of an earlier week.
  const timelineDay = $derived.by(() => {
    if (selected >= 0) return selected;
    if (week === 0) return (new Date().getDay() + 6) % 7;
    const last = view?.days.findLastIndex((d) => d.counted || d.alone) ?? -1;
    return last < 0 ? 6 : last;
  });
  const names = $derived(new Map((projects.data ?? []).map((p) => [p.id, p.name])));

  function move(by: number) {
    week = Math.max(0, week + by);
    selected = -1;
  }
</script>

<svelte:head><title>My week · Tandem</title></svelte:head>

<main class="layout week" id="main" tabindex="-1">
  <div class="col-main">
    <div class="title-row">
      <div>
        <p class="today">{fullDay.format(new Date())}</p>
        <h1>{week === 0 ? `${greeting()}${member.data ? `, ${member.data.display_name}` : ''}` : 'An earlier week'}</h1>
      </div>
      {#if !never}
        <div class="week-nav" role="group" aria-label="Week navigation">
          <button type="button" class="pill arrow" onclick={() => move(1)} aria-label="Previous week">‹</button>
          <span class="date" aria-live="polite">{monthDay.format(dates[0])} – {monthDay.format(dates[6])}</span>
          <button type="button" class="pill arrow" onclick={() => move(-1)} disabled={week === 0} aria-label="Next week">›</button>
        </div>
      {/if}
    </div>

    <Problem error={overview.error ?? projects.error} retry={() => overview.refetch()} />

    {#if never}
      <section class="card welcome" aria-labelledby="welcome-title">
        <div>
          <h2 id="welcome-title">Nothing counted yet</h2>
          <p>Add this computer and your hours show up here a few minutes after you start working. Your agent has already taken the back seat.</p>
          <div class="actions">
            <a class="pill pill--primary" href="/setup">Add this computer</a>
            <a class="pill" href="/settings#editors">Just use a WakaTime plugin</a>
          </div>
        </div>
        <TandemBike riders="agent" />
      </section>
    {:else}
    <div class="stats">
      <div class="card stat stat--lead">
        <span class="stat-label">Counted time</span>
        <strong class="stat-value">{loading ? '–' : duration(shown.counted)}</strong>
        <span class="stat-note">{selected >= 0 ? dayLong.format(dates[selected]) : week === 0 ? 'This week' : 'Week total'}</span>
      </div>
      <div class="card stat stat--tandem">
        <span class="stat-label">With your agent</span>
        <strong class="stat-value">{loading ? '–' : duration(shown.withAgent)}</strong>
        <span class="stat-note">{!loading && !shown.withAgent && !shown.alone ? 'No agent runs recorded yet' : 'Counted, part of your total'}</span>
      </div>
      <div class="card stat stat--solo">
        <span class="stat-label">Agent alone</span>
        <strong class="stat-value">{loading ? '–' : duration(shown.alone)}</strong>
        <span class="stat-note">Not counted</span>
      </div>
      <div class="card stat">
        <span class="stat-label">From your input</span>
        {#if !loading && shown.counted}<span class="chip">{Math.round((shown.direct / shown.counted) * 100)}%</span>{/if}
        <strong class="stat-value">{loading ? '–' : duration(shown.direct)}</strong>
        <span class="stat-note">{!loading && shown.inferred ? `${duration(shown.inferred)} estimated` : 'Backed by direct activity'}</span>
      </div>
    </div>

    <DayTimeline from={dates[timelineDay]} to={dates[timelineDay + 1]} {names} />

    <WeekChart days={view?.days ?? Array(7).fill(empty)} {dates} {loading} bind:selected />

    {#if overview.data?.provisional}<p class="message" role="status">New activity is being counted.</p>{/if}

    <section class="card projects" aria-labelledby="project-title">
      <div class="card-head">
        <h2 id="project-title">Projects</h2>
        <div class="card-actions">
          {#if selected >= 0}<button type="button" class="pill" onclick={() => (selected = -1)}>Show week</button>{/if}
        </div>
      </div>
      {#if loading && !projects.error}
        <div class="mt-3 grid gap-2">{#each [0, 1, 2] as i (i)}<Skeleton height="3.1rem" index={i} />{/each}</div>
      {:else if rows.length}
        <ProjectGrid {rows} {dates} {selected} />
      {:else}
        <p class="empty">No recorded time for this week.</p>
      {/if}
    </section>

    {#if problems.data}
      <ProblemLoops
        {loops}
        seconds={selected < 0 ? problems.data.your_seconds : null}
        {names}
      />
    {:else if problems.error}
      <Problem error={problems.error} retry={() => problems.refetch()} />
    {/if}

    <Breakdown {dates} {selected} />
    <RecentWeeks />
    {/if}
  </div>

  <aside class="col-side">
    <section class="card recorder" aria-label="Activity">
      <p class="status" data-state={live ? 'on' : 'off'} aria-live="polite">
        {#if !overview.data}Loading{:else if live}Receiving activity{:else if never}No activity yet{:else}Last activity {when(overview.data.last_activity_at)}{/if}
      </p>
    </section>

    {#if overview.data?.sources.length}
      <section class="card tools" aria-labelledby="tools-title">
        <h2 id="tools-title">{week === 0 ? 'Reporting this week' : 'Reported that week'}</h2>
        <ul>
          {#each overview.data.sources as source (source.source_id)}
            <li><span>{sourceName(source.source_id)}</span><time datetime={source.last_at}>{when(source.last_at)}</time></li>
          {/each}
        </ul>
      </section>
    {/if}

    {#if split.length}
      <section class="card split" aria-labelledby="split-title">
        <h2 id="split-title">Where the time went</h2>
        <div class="split-bar" aria-hidden="true">
          {#each split as part (part.id)}<span class="tone-{part.tone}" style:flex-grow={part.seconds / splitTotal}></span>{/each}
        </div>
        <ul class="split-list">
          {#each split as part (part.id)}
            {@const share = (part.seconds / splitTotal) * 100}
            <li class="tone-{part.tone}"><i></i><span>{part.name}</span><b>{share < 1 ? '<1%' : `${Math.round(share)}%`}</b></li>
          {/each}
        </ul>
      </section>
    {/if}

    <nav class="card setup-list" aria-label="Setup">
      <a class="setup-link tone-3" href="/setup" data-icon-hover><span class="icon"><Icon name="download" size={18} /></span><span><strong>Add this computer</strong><small>Install the Tandem recorder</small></span><Icon name="chevron-right" size={16} /></a>
      <a class="setup-link tone-0" href="/settings#editors" data-icon-hover><span class="icon"><Icon name="code" size={18} /></span><span><strong>Connect your editors</strong><small>One key for any WakaTime plugin</small></span><Icon name="chevron-right" size={16} /></a>
      <a class="setup-link tone-1" href="/settings#devices" data-icon-hover><span class="icon"><Icon name="key-round" size={18} /></span><span><strong>Devices and keys</strong><small>What can send activity</small></span><Icon name="chevron-right" size={16} /></a>
      <a class="setup-link tone-2" href="/settings#apps" data-icon-hover><span class="icon"><Icon name="shield-check" size={18} /></span><span><strong>Apps with access</strong><small>See and revoke what reads your hours</small></span><Icon name="chevron-right" size={16} /></a>
    </nav>

    <details class="card privacy">
      <summary>Privacy &amp; tracking</summary>
      <p>Tandem stores activity as times, types and project names. File contents, paths, prompts and keystrokes are never sent.</p>
      <p>Counted time comes from your own activity and short, bounded estimates. Your agent working alone is shown but not counted.</p>
      <p>Detailed events are deleted after about a month. Your totals stay.</p>
    </details>
  </aside>
</main>
