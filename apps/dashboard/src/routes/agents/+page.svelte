<!-- SPDX-License-Identifier: AGPL-3.0-only
     Agents: each agent you ran this week, how long it ran, and how much of that you were there for. Plans and prices
     are typed in here and stay in this browser; Tandem can't read them from the agents yet. -->
<script lang="ts">
  import { createQuery } from '@tanstack/svelte-query';
  import { agentRows } from '#lib/agents.ts';
  import { api, unwrap } from '#lib/api/client.ts';
  import { partLabel, percent, producedRows } from '#lib/breakdown.ts';
  import AgentMark from '#lib/components/AgentMark.svelte';
  import WeekChart from '#lib/components/WeekChart.svelte';
  import WeekHead from '#lib/components/WeekHead.svelte';
  import { dayLong, duration, when } from '#lib/format.ts';
  import { money, perHour, plans, setPlan, TIERS } from '#lib/plans.svelte.ts';
  import { monthBreakdown } from '#lib/queries.ts';
  import BarList from '#lib/ui/charts/BarList.svelte';
  import Problem from '#lib/ui/Problem.svelte';
  import { weekData } from '#lib/week-data.svelte.ts';
  import { chosen } from '#lib/week-state.svelte.ts';

  const data = weekData();
  const { overview } = data;

  const from = $derived(data.dates[chosen.day < 0 ? 0 : chosen.day]);
  const to = $derived(data.dates[chosen.day < 0 ? 7 : chosen.day + 1]);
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
  const withYou = $derived(days.slice(chosen.day < 0 ? 0 : chosen.day, chosen.day < 0 ? 7 : chosen.day + 1).reduce((a, d) => a + d.withAgent, 0));
  const range = $derived(chosen.day >= 0 ? dayLong.format(data.dates[chosen.day]) : chosen.week === 0 ? 'This week' : 'That week');
  const count = new Intl.NumberFormat('en', { notation: 'compact', maximumFractionDigits: 1 });
  const tokens = (n: number | null | undefined) => (n == null ? '–' : count.format(n));
  const loading = $derived(!breakdown.data);
  // On a phone one agent is shown in full; the rest sit in a short list under it. Desktop shows every card.
  let picked = $state<string | null>(null);
  const featured = $derived(rows.find((r) => r.id === picked) ?? rows[0]);
  const others = $derived(rows.filter((r) => r !== featured));

  // Plans: typed in here, kept in this browser, spread over this month's productive hours.
  const month = createQuery(() => monthBreakdown());
  const monthRows = $derived(new Map((month.data ? agentRows(month.data) : []).map((r) => [r.id, r])));
  const rate = (id: string) => {
    const plan = plans[id];
    return plan ? perHour(plan.price, monthRows.get(id)?.withYou ?? 0) : null;
  };
  let editing = $state<string | null>(null);
  let tier = $state('Pro');
  let price = $state(20);
  function edit(id: string) {
    editing = id;
    tier = plans[id]?.tier ?? 'Pro';
    price = plans[id]?.price ?? 20;
  }
  function save(id: string) {
    setPlan(id, { tier, price: Math.max(0, Number(price) || 0) });
    editing = null;
  }
</script>

<svelte:head><title>Agents · Tandem</title></svelte:head>

<main class="view" id="main" tabindex="-1">
  <WeekHead title="Agents" dates={data.dates}>
    <p>Each agent you ran, and how much of it you were there for.</p>
  </WeekHead>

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
      <h2 id="no-agents">No agent runs {chosen.day >= 0 ? 'that day' : chosen.week === 0 ? 'this week' : 'that week'}</h2>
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
        <li class="card agent" class:is-picked={row === featured}>
          <div class="agent-cap is-{row.material}">
            <div class="agent-cap-top">
              <h2 class="agent-name"><AgentMark material={row.material} name={row.name} />{row.name}</h2>
              <button type="button" class="plan-edit" onclick={() => (editing === row.id ? (editing = null) : edit(row.id))} aria-expanded={editing === row.id}>
                {plans[row.id] ? 'Edit plan' : 'Add plan'}
              </button>
            </div>
            <p class="agent-meta">{plans[row.id] ? `${plans[row.id].tier} · ${money(plans[row.id].price)}/mo` : row.lastAt ? `Last report ${when(row.lastAt)}` : 'No plan set'}</p>
          </div>
          <div class="agent-rail" aria-hidden="true"><i></i><i></i></div>
          <div class="agent-body">
            <div class="agent-share">
              <span>With you</span>
              <strong>{row.share == null ? '–' : percent(row.share)}</strong>
            </div>
            <div class="tube" aria-hidden="true"><i style:width="{(row.share ?? 0) * 100}%"></i></div>
            <dl class="agent-figures">
              <div><dt>Agent time</dt><dd>{duration(row.ran)}</dd></div>
              <div><dt>Counted with you</dt><dd>{duration(row.withYou)}</dd></div>
              <div><dt>This month with you</dt><dd>{month.data ? duration(monthRows.get(row.id)?.withYou ?? 0) : '–'}</dd></div>
              <div><dt>Per productive hour</dt><dd class:is-quiet={rate(row.id) == null}>{rate(row.id) != null ? money(rate(row.id) ?? 0) : plans[row.id] ? '–' : 'No plan'}</dd></div>
            </dl>
            {#if editing === row.id}
              <form class="plan-form" onsubmit={(e) => (e.preventDefault(), save(row.id))}>
                <label class="field">
                  <span>Plan</span>
                  <select class="input" bind:value={tier}>
                    {#each TIERS as t (t)}<option value={t}>{t}</option>{/each}
                  </select>
                </label>
                <label class="field">
                  <span>Dollars a month</span>
                  <input class="input" type="number" min="0" step="1" inputmode="decimal" bind:value={price} />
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
      <WeekChart {days} dates={data.dates} loading={!data.view} agentOnly bind:selected={chosen.day} />
      <section class="card panel reads" aria-labelledby="reads-title">
        <div>
          <h2 id="reads-title">What Tandem reads</h2>
          <p>Read on your device, from each agent's own hooks and logs. Only short labels and counts leave it.</p>
        </div>
        <ul class="reads-list">
          <li>When each run starts and ends</li>
          <li>The agent and model name</li>
          <li>Token counts per run</li>
          <li>Lines added and removed</li>
        </ul>
        <ul class="reads-list reads-list--never" aria-label="Never sent">
          <li>Prompts and replies</li>
          <li>Commands and file contents</li>
          <li>File paths</li>
          <li>Web addresses and page titles</li>
        </ul>
      </section>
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
