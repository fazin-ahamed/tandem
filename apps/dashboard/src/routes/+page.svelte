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
  import Mark from '#lib/components/Mark.svelte';
  import PairArt from '#lib/components/PairArt.svelte';
  import Ribbon from '#lib/components/Ribbon.svelte';
  import TopProjects from '#lib/components/TopProjects.svelte';
  import WeekHead from '#lib/components/WeekHead.svelte';
  import { dayLong, duration, weekdayShort } from '#lib/format.ts';
  import { countedSeconds, creditBreakdown, summarise, withAgentSeconds } from '#lib/overview.ts';
  import { frame, sessions } from '#lib/timeline.ts';
  import Problem from '#lib/ui/Problem.svelte';
  import Skeleton from '#lib/ui/Skeleton.svelte';
  import { me as meQuery } from '#lib/queries.ts';
  import { weekData } from '#lib/week-data.svelte.ts';
  import { chosen } from '#lib/week-state.svelte.ts';
  import { edgeParam, ymd } from '#lib/week.ts';

  const data = weekData();
  const { overview, projects } = data;

  const member = createQuery(meQuery);
  const answers = $derived(member.data?.review?.answered ?? 0);
  const loading = $derived(!data.view);
  const never = $derived(Boolean(overview.data && !overview.data.first_activity_at && !overview.data.last_activity_at));
  const empty = { counted: 0, withAgent: 0, alone: 0, direct: 0, inferred: 0, delegatedMs: 0 };
  const shown = $derived.by(() => {
    const days = data.view?.days ?? Array(7).fill(empty);
    const picked = chosen.day < 0 ? days : [days[chosen.day]];
    return picked.reduce(
      (sum, d) => ({
        counted: sum.counted + d.counted,
        withAgent: sum.withAgent + d.withAgent,
        direct: sum.direct + d.direct,
        inferred: sum.inferred + d.inferred,
        delegatedMs: sum.delegatedMs + d.delegatedMs,
      }),
      { ...empty },
    );
  });

  // Chart and week totals share one overview read.
  const fortnight = $derived.by(() => {
    if (data.period) return data.view?.days ?? data.dates.slice(1).map(()=>empty);
    return summarise(overview.data?.days ?? [], [], 14, overview.data?.activity).days;
  });

  const activity = $derived.by(() => {
    const daily = overview.data?.activity?.slice(data.weekStart);
    if (!daily || overview.data?.activity?.length !== data.chartDates.length) return null;
    const selected = chosen.day < 0 ? daily : daily.slice(chosen.day, chosen.day + 1);
    const clock = selected.reduce((sum, day) => ({
      combined: sum.combined + day.combined_activity_ms,
      agent: sum.agent + day.agent_wall_ms,
      overlap: sum.overlap + day.overlap_ms,
    }), { combined: 0, agent: 0, overlap: 0 });
    return { ...clock, reasons: creditBreakdown(selected) };
  });
  const fortnightDates = $derived(data.chartDates);
  function pick(i: number) {
    const day = i - data.weekStart;
    if (data.period || day < 0) return goto('/dashboard?day=' + ymd(fortnightDates[i]));
    chosen.day = chosen.day === day ? -1 : day;
  }

  // Like for like: this week against last week up to the same day.
  const change = $derived.by(() => {
    if (!data.view || data.period) return null;
    const through = chosen.week === 0 ? (new Date().getDay() + 6) % 7 : 6;
    const before = chosen.day >= 0 ? data.view.previous[chosen.day] : data.view.previous.slice(0, through + 1).reduce((a, b) => a + b, 0);
    if (!before) return null;
    return Math.round(((shown.counted - before) / before) * 100);
  });
  const range = $derived(chosen.day >= 0 ? dayLong.format(data.dates[chosen.day]) : data.period?.label ?? (chosen.week === 0 ? 'this week' : 'that week'));

  // The day drawn on the ribbon, from the read the recent list makes too.
  const dialDay = $derived<[Date, Date] | null>(data.period ? null : [data.dates[data.timelineDay], data.dates[data.timelineDay + 1]]);
  const dial = createQuery(() => {
    const edges = dialDay ? edgeParam(dialDay) : '';
    return {
      queryKey: ['overview', 'timeline', edges],
      queryFn: () => unwrap(api.GET('/api/v1/timeline', { params: { query: { edges } } })),
      enabled: !!dialDay,
    };
  });
  const segments = $derived(dialDay ? (dial.data?.segments ?? []) : []);
  const ribbon = $derived(dialDay ? frame(segments, dialDay[0].getTime(), dialDay[1].getTime()) : null);
  // Read the clock again whenever new data arrives, so the marker moves with it.
  const now = $derived((dial.dataUpdatedAt, Date.now()));
  const sittings = $derived(sessions(segments).filter((s) => s.counted).length);
  const dialName = $derived(dialDay?.[0].toDateString() === new Date().toDateString() ? 'Today' : dayLong.format(dialDay?.[0]));

  const kinds = $derived({ you: Math.max(0, shown.counted - shown.withAgent), withAgent: shown.withAgent, alone: activity ? (activity.agent - activity.overlap) / 1000 : null });
  const total = $derived(loading ? '–' : duration(shown.counted));

  // The shown week as a spreadsheet, made here from what's already on screen.
  function exportWeek() {
    const hours = (s: number) => (s / 3600).toFixed(2);
    const lines = [['date', 'project', 'counted_hours', 'with_agent_hours', 'project_agent_outside_credit_hours_non_additive'].join(',')];
    for (const row of overview.data?.days ?? []) {
      const day = row.day - data.weekStart;
      if (day < 0 || (chosen.day >= 0 && day !== chosen.day)) continue;
      const date = data.dates[day];
      const name = (data.names.get(row.project_id) ?? 'Unnamed project').replaceAll('"', '""');
      lines.push([ymd(date), `"${name}"`, hours(countedSeconds(row)), hours(withAgentSeconds(row)), hours(row.agent_alone_seconds)].join(','));
    }
    const link = document.createElement('a');
    link.href = URL.createObjectURL(new Blob([lines.join('\n') + '\n'], { type: 'text/csv' }));
    link.download = `tandem-${ymd(data.dates[0])}.csv`;
    link.click();
    URL.revokeObjectURL(link.href);
  }
</script>

<svelte:head><title>Overview · Tandem</title></svelte:head>

{#snippet buttons()}
  <button type="button" class="pill only-wide" data-tip="Agent time can overlap between projects. Do not sum those rows." aria-describedby="export-note" onclick={exportWeek} disabled={!overview.data}><Icon name="download" size={16} />Export</button>
  <span id="export-note" class="sr-only">Agent time can overlap between projects. Do not sum those rows.</span>
{/snippet}

<main class="view overview-page" id="main" tabindex="-1">
  <WeekHead title="Overview" dates={data.dates} nav={!never} actions={never ? undefined : buttons} />
  <Problem error={overview.error ?? projects.error} retry={() => overview.error ? overview.refetch() : projects.refetch()} />
  {#if answers}
    <section class="card invite" aria-label="Sent projects">
      <p><strong>{answers === 1 ? 'A program answered you' : `${answers} answers from programs`}</strong></p>
      <a class="pill pill--primary" href="/send">Read {answers === 1 ? 'it' : 'them'}</a>
    </section>
  {/if}
  {#if never}
    <section class="card welcome" aria-labelledby="welcome-title">
      <div>
        <h2 id="welcome-title">Your agent’s waiting for you.</h2>
        <p>Add this computer and your hours show up here a few minutes after you start working.</p>
        <div class="actions">
          <a class="pill pill--primary" href="/setup">Add this computer</a>
          <a class="pill" href="/settings?section=devices">Use a WakaTime plugin</a>
        </div>
      </div>
      <PairArt />
    </section>
  {:else}
    <section class="hero" aria-label="Totals">
      <div class="hero-top">
        <div class="stat">
          <p class="hero-big">{total}</p>
          <p class="hero-line">
            counted {range}
            {#if change != null}<span class="stat-change" class:is-down={change < 0}>{change > 0 ? '+' : ''}{change}%</span> vs last week{/if}
          </p>
        </div>
        <dl class="hero-kinds">
          <div><Mark agent={false} /><dt>just you</dt><dd>{loading ? '–' : duration(kinds.you)}</dd></div>
          <div><Mark /><dt>in tandem</dt><dd>{loading ? '–' : duration(kinds.withAgent)}</dd></div>
          <div class="is-quiet"><Mark you={false} /><dt>agent alone</dt><dd>{loading ? '–' : kinds.alone === null ? 'Unavailable' : duration(kinds.alone)}</dd></div>
        </dl>
      </div>
      {#if dialDay && ribbon}
        <div class="hero-day">
          <p><strong>{dialName}</strong>{data.view ? duration(data.view.days[data.timelineDay].counted) : '–'}{#if dial.data}, {sittings} {sittings === 1 ? 'session' : 'sessions'}{/if}</p>
          <div class="day-pick" role="group" aria-label="Day">
            {#each data.dates.slice(0, 7) as date, i (i)}
              <button type="button" class:is-open={i === data.timelineDay} aria-label={dayLong.format(date)} aria-pressed={chosen.day === i} disabled={date.getTime() > Date.now()} onclick={() => (chosen.day = chosen.day === i ? -1 : i)}>{weekdayShort.format(date)}</button>
            {/each}
          </div>
        </div>
        {#if dial.data}
          <Ribbon {segments} view={ribbon} names={data.names} now={now < dialDay[1].getTime() ? now : null} />
        {:else if dial.error}
          <Problem error={dial.error} retry={() => dial.refetch()} />
        {:else}
          <Skeleton height="10.25rem" />
        {/if}
      {/if}
      <div class="hero-notes">
      {#if activity?.reasons.length}
        <details class="hero-note credit-breakdown">
          <summary>What counted{shown.inferred > 0 ? ` · ${duration(shown.inferred)} estimated` : ''}</summary>
          <dl>
            {#each activity.reasons as [label, ms] (label)}
              <div><dt>{label}</dt><dd>{duration(ms / 1000)}</dd></div>
            {/each}
          </dl>
          <p>Each moment counts once. The total uses milliseconds before rounding.</p>
        </details>
      {:else if shown.inferred >= 60}
        <p class="hero-note">{duration(shown.inferred)} of it is estimated</p>
      {/if}
      {#if activity && activity.agent > 0}
        <details class="hero-note">
          <summary><strong>{duration(activity.combined / 1000)}</strong> of activity across all projects</summary>
          <p>Agents ran for {duration(activity.agent / 1000)}. Of that, {duration(activity.overlap / 1000)} overlapped your work. This clock counts each moment once, even across parallel projects. It uses full intervals before weighting and adds no credit.</p>
        </details>
      {/if}
      {#if shown.delegatedMs >= 1000}
        <details class="hero-note">
          <summary><strong>{duration(shown.counted + shown.delegatedMs / 1000)}</strong> with delegated work</summary>
          <p>Includes {duration(shown.delegatedMs / 1000)} for work you directed. Tandem automatically checks for progress, follow-up and overlap. This private estimate uses recent records. Programs and rankings use the human total above.</p>
        </details>
      {/if}
      {#if !loading && shown.delegatedMs < 1000 && ['strict-v4', 'strict-v5'].includes(overview.data?.policy_id ?? '')}
        {#if data.delegationRequested}
          <p>Less than a second of private delegated credit in this period.</p>
        {:else}
          <button type="button" class="text-button" onclick={data.requestDelegation}>Show private delegated estimate</button>
        {/if}
      {/if}
      </div>
    </section>

    <FortnightChart ranged={!!data.period} days={fortnight} dates={fortnightDates} selected={chosen.day < 0 ? -1 : chosen.day + data.weekStart} {loading} onpick={pick} />
    <AgentFuel />
    <div class="layout overview">
      <RecentSessions dates={data.period?.dates} names={data.names} href="/sessions{chosen.query}" limit={6} />
      <section class="open top-projects" aria-labelledby="top-projects">
        <div class="card-head">
          <h2 id="top-projects">Projects</h2>
          <a class="pill pill--small" href="/projects{chosen.query}">All projects</a>
        </div>
        <TopProjects rows={data.rows} selected={chosen.day} limit={5} />
      </section>
    </div>

    <ResearchInvite />
    <p class="rule"><a href="/settings?section=learning">How the shared model is doing</a></p>
  {/if}
</main>
