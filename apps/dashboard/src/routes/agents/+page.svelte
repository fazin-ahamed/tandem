<!-- SPDX-License-Identifier: AGPL-3.0-only
     Tool activity for the selected range. Prices stay in this browser. -->
<script lang="ts">
  import { page } from '$app/state';
  import UsageLimits from '#lib/components/UsageLimits.svelte';
  import { createQuery } from '@tanstack/svelte-query';
  import { agentRows } from '#lib/agents.ts';
  import { api, unwrap } from '#lib/api/client.ts';
  import { partLabel, percent, producedRows } from '#lib/breakdown.ts';
  import AgentMark from '#lib/components/AgentMark.svelte';
  import { goto } from '$app/navigation';
  import { ymd } from '#lib/week.ts';
  import FortnightChart from '#lib/components/FortnightChart.svelte';
  import WeekChart from '#lib/components/WeekChart.svelte';
  import WeekHead from '#lib/components/WeekHead.svelte';
  import { dayLong, duration, when } from '#lib/format.ts';
  import { money, perHour, plans, setPlan, supportsPlan, tierName, TIERS } from '#lib/plans.svelte.ts';
  import { toolLimits, monthBreakdown } from '#lib/queries.ts';
  import BarList from '#lib/ui/charts/BarList.svelte';
  import Problem from '#lib/ui/Problem.svelte';
  import { weekData } from '#lib/week-data.svelte.ts';
  import { chosen } from '#lib/week-state.svelte.ts';

  const data = weekData();
  const { overview } = data;

  // Breakdown requests are limited to 400 elapsed days, including clock changes.
  let pageBack = $state(0);
  $effect(() => { void page.url.search; pageBack = 0; });
  const last = $derived(chosen.day < 0 ? Math.max(1,data.dates.length - 1 - pageBack) : chosen.day + 1);
  const first = $derived(chosen.day < 0 ? Math.max(0,last - 399) : chosen.day);
  const from = $derived(data.dates[first]);
  const to = $derived(data.dates[last]);
  // The same read the Overview's breakdown makes, so moving between the pages costs nothing.
  const breakdown = createQuery(() => ({
    queryKey: ['breakdown', from.getTime(), to.getTime()],
    queryFn: () => unwrap(api.GET('/api/v1/breakdown', { params: { query: { from: from.toISOString(), to: to.toISOString() } } })),
  }));

  const rows = $derived(breakdown.data ? agentRows(breakdown.data, overview.data?.sources) : []);
  const models = $derived(breakdown.data?.agent.dimensions.find((d) => d.name === 'model'));
  const empty = { counted: 0, withAgent: 0, alone: 0 };
  // The chart draws only agent time: with you, then without you.
  const days = $derived((data.view?.days ?? Array(7).fill(empty)).map((d) => ({ counted: d.withAgent, withAgent: d.withAgent, alone: d.alone })));
  const withYou = $derived(days.slice(first, last).reduce((a, d) => a + d.withAgent, 0));
  const range = $derived(data.period ? (data.dates.length > 400 ? ymd(from) + ' – ' + ymd(data.dates[last - 1]) : data.period.label) : chosen.day >= 0 ? dayLong.format(data.dates[chosen.day]) : chosen.week === 0 ? 'This week' : 'That week');
  const count = new Intl.NumberFormat('en', { notation: 'compact', maximumFractionDigits: 1 });
  const tokens = (n: number | null | undefined) => (n == null ? '–' : count.format(n));
  const loading = $derived(!breakdown.data);
  // On a phone one agent is shown in full; the rest sit in a short list under it. Desktop shows every card.
  let picked = $state<string | null>(page.url.searchParams.get('tool'));
  const featured = $derived(rows.find((r) => r.id === picked) ?? rows[0]);
  const others = $derived(rows.filter((r) => r !== featured));

  // Plans: typed in here, kept in this browser, spread over this month's productive hours.
  const month = createQuery(() => monthBreakdown());
  const monthRows = $derived(new Map((month.data ? agentRows(month.data) : []).map((r) => [r.id, r])));
  const limits = createQuery(()=>({...toolLimits(),enabled:rows.some(r => supportsPlan(r.id))}));
  const snapshot = (id: string) => supportsPlan(id) ? limits.data?.find(item => item.tool === (id === 'claude' ? 'claude-code' : id)) : undefined;
  const detected = (id: string) => tierName(snapshot(id)?.tier);
  const rate = (id: string) => {
    const plan = plans[id];
    return plan ? perHour(plan.price, monthRows.get(id)?.withYou ?? 0) : null;
  };
  let editing = $state<string | null>(null);
  let tier = $state('Pro');
  let price = $state<number>();
  function edit(id: string) {
    editing = id;
    tier = detected(id) || plans[id]?.tier || 'Pro';
    price = plans[id]?.price ?? (tier === 'Free' ? 0 : undefined);
  }
  function save(id: string) {
    setPlan(id, { tier, price: Math.max(0, Number(price) || 0) });
    editing = null;
  }
</script>

<svelte:head><title>Tools · Tandem</title></svelte:head>

<main class="view" id="main" tabindex="-1">
  <WeekHead title="Tools" dates={data.dates}>
    <p>Agent runs, editor activity and languages.</p>
  </WeekHead>

  {#if data.dates.length > 400}
    <div class="actions">
      <button class="pill" disabled={!first} onclick={()=>pageBack+=399}>Earlier</button>
      <span>{range}</span>
      <button class="pill" disabled={!pageBack} onclick={()=>pageBack-=399}>Newer</button>
    </div>
  {/if}
  <Problem error={breakdown.error ?? overview.error} retry={() => breakdown.refetch()} />

  <section class="card strip strip--four" aria-label="Agent totals">
    <div class="strip-cell">
      <p class="strip-label"><i class="swatch swatch--solo"></i>Agent time</p>
      <p class="strip-big">{loading ? '–' : duration(breakdown.data?.agent.total_seconds ?? 0)}</p>
      <p class="rule">{range}, overlapping runs once</p>
    </div>
    <div class="strip-cell">
      <p class="strip-label"><i class="swatch swatch--tandem"></i>Counted with you</p>
      <p class="strip-big">{data.view ? duration(withYou) : '–'}</p>
      <p class="rule">Your time while an agent ran</p>
    </div>
    <div class="strip-cell">
      <p class="strip-label">Runs ended</p>
      <p class="strip-big">{loading ? '–' : (breakdown.data?.produced.runs_ended ?? 0)}</p>
      <p class="rule">{breakdown.data ? `${breakdown.data.produced.runs_with_tokens} reported tokens` : ''}</p>
    </div>
    <div class="strip-cell">
      <p class="strip-label">Tokens in · out</p>
      <p class="strip-big">{tokens(breakdown.data?.produced.input_tokens)} · {tokens(breakdown.data?.produced.output_tokens)}</p>
      <p class="rule">Cache reads left out</p>
    </div>
  </section>

  {#if breakdown.data && !rows.length}
    <section class="card panel" aria-labelledby="no-agents">
      <h2 id="no-agents">No agent runs {data.period ? 'in this range' : chosen.day >= 0 ? 'that day' : chosen.week === 0 ? 'this week' : 'that week'}</h2>
      <p>Connect Claude Code, Codex, Cursor or another agent and its runs show up here.</p>
      <p><a class="pill pill--primary" href="/settings?section=devices">Connect an agent</a></p>
    </section>
  {:else if rows.length}
    {#if others.length}
      <div class="agent-chips" role="group" aria-label="Show agent">
        {#each rows as row (row.id)}
          <button type="button" class="agent-chip" aria-pressed={row === featured} onclick={() => (picked = row.id)}>
            <AgentMark material={row.material} name={row.name} />{row.name}
          </button>
        {/each}
      </div>
    {/if}
    <ul class="agents" aria-label="Agents">
      {#each rows as row (row.id)}
        <li id={"tool-"+row.id} class="card agent" class:is-picked={row === featured}>
          <div class="agent-cap is-{row.material}">
            <div class="agent-cap-top">
              <h2 class="agent-name"><AgentMark material={row.material} name={row.name} />{row.name}</h2>
              {#if supportsPlan(row.id)}<button type="button" class="plan-edit" onclick={() => (editing === row.id ? (editing = null) : edit(row.id))} aria-expanded={editing === row.id}>
                {plans[row.id] ? 'Edit plan' : detected(row.id) ? 'Set price' : 'Add plan'}
              </button>{/if}
            </div>
            <p class="agent-meta">{supportsPlan(row.id) && plans[row.id] ? `${detected(row.id) || plans[row.id].tier} · ${money(plans[row.id].price)}/mo` : detected(row.id) || (row.lastAt ? `Last report ${when(row.lastAt)}` : 'Activity tracked')}</p>
          </div>
          <div class="agent-rail" aria-hidden="true"><i></i><i></i></div>
          <div class="agent-body">
            <div class="agent-share">
              <span>With you</span>
              <strong>{row.share == null ? '–' : percent(row.share)}</strong>
            </div>
            <div class="tube" aria-hidden="true"><i style:width="{(row.share ?? 0) * 100}%"></i></div>
            <UsageLimits snapshot={snapshot(row.id)} />
            <dl class="agent-figures">
              <div><dt>Agent time</dt><dd>{duration(row.ran)}</dd></div>
              <div><dt>Counted with you</dt><dd>{duration(row.withYou)}</dd></div>
              <div><dt>This month with you</dt><dd>{month.data ? duration(monthRows.get(row.id)?.withYou ?? 0) : '–'}</dd></div>
              {#if supportsPlan(row.id) && plans[row.id]}
                <div><dt>Monthly fee / shared hour</dt><dd>{rate(row.id) != null ? money(rate(row.id) ?? 0) : 'After 1h'}</dd></div>
              {/if}
            </dl>
            {#if editing === row.id}
              <form class="plan-form" onsubmit={(e) => (e.preventDefault(), save(row.id))}>
                <label class="field">
                  <span>Plan</span>
                  <select class="input" bind:value={tier} disabled={!!detected(row.id)}>
                    {#if detected(row.id)}<option value={detected(row.id)}>{detected(row.id)}</option>{:else}
                    {#each TIERS as t (t)}<option value={t}>{t}</option>{/each}{/if}
                  </select>
                </label>
                <label class="field">
                  <span>Dollars a month</span>
                  <input class="input" type="number" min="0" step="0.01" required inputmode="decimal" bind:value={price} />
                </label>
                <div class="plan-actions">
                  <button type="submit" class="pill pill--primary pill--small">Save plan</button>
                  {#if plans[row.id]}<button type="button" class="pill pill--small" onclick={() => (setPlan(row.id, null), (editing = null))}>Remove</button>{/if}
                </div>
                <p class="rule">Kept in this browser only.</p>
              </form>
            {/if}
          </div>
        </li>
      {/each}
    </ul>
    {#if others.length}
      <section class="card agent-others" aria-labelledby="others-title">
        <div class="card-head">
          <h2 id="others-title">Other agents</h2>
          <a href="/settings?section=devices">Connect agent</a>
        </div>
        <ul>
          {#each others as row (row.id)}
            <li>
              <button type="button" class="agent-row" onclick={() => (picked = row.id)}>
                <span class="agent-tile is-{row.material}"><AgentMark material={row.material} name={row.name} /></span>
                <span class="agent-row-main">
                  <span class="agent-row-top"><strong>{row.name}</strong><span>{row.share == null ? '–' : percent(row.share)}</span></span>
                  <span class="tube tube--thin" aria-hidden="true"><i style:width="{(row.share ?? 0) * 100}%"></i></span>
                  <span class="agent-row-sub">{duration(row.ran)} agent time · {duration(row.withYou)} with you</span>
                </span>
              </button>
            </li>
          {/each}
        </ul>
      </section>
    {/if}
  {/if}

  <div class="layout overview agents-layout">
    <div class="col-main">
      {#if data.period}
        {#if data.view}
          <FortnightChart ranged agentOnly days={days.slice(first,last)} dates={data.dates.slice(first,last)} onpick={i=>goto('/agents?day='+ymd(data.dates[first+i]))} />
        {/if}
      {:else}
        <WeekChart {days} dates={data.dates} loading={!data.view} agentOnly bind:selected={chosen.day} />
      {/if}
      {#each breakdown.data?.counted.filter(d=>['editor','language'].includes(d.name)) ?? [] as dimension (dimension.name)}
        <section class="card panel">
          <h2>{dimension.name==='editor' ? 'Editing tools' : 'Languages'}</h2>
          <BarList rows={dimension.parts.map(part=>({id:part.state+(part.value??''),label:partLabel(part,dimension.name),value:part.seconds}))}
            label={dimension.name} of={breakdown.data?.total_seconds ?? 0} format={duration} formatShare={percent} emptyText="No activity reported." />
        </section>
      {/each}
      {#if rows.some(row => supportsPlan(row.id))}
        <p class="rule">Prices stay in this browser. Hourly cost divides the monthly fee by time together after one shared hour.</p>
      {/if}

    </div>
    <div class="col-side">
      <section class="card panel" aria-labelledby="models-title">
        <div class="card-head"><h2 id="models-title">Models</h2><span class="rule">{range}</span></div>
        {#if models && breakdown.data}
          <BarList
            rows={models.parts.map((part) => ({ id: part.state + (part.value ?? ''), label: part.value ?? partLabel(part, 'model'), value: part.seconds }))}
            label="Agent time by model"
            of={breakdown.data.agent.total_seconds}
            format={duration}
            formatShare={percent}
          />
        {:else}
          <p class="rule">{loading ? 'Loading' : 'No model reported'}</p>
        {/if}
      </section>
      <section class="card panel" aria-labelledby="produced-title">
        <h2 id="produced-title">What agents produced</h2>
        {#if breakdown.data}
          <dl class="figures">
            {#each producedRows(breakdown.data.produced) as row (row.label)}
              <div><dt>{row.label}</dt><dd class:is-quiet={row.missing}>{row.value}</dd></div>
            {/each}
          </dl>
        {/if}
      </section>
    </div>
  </div>

</main>
