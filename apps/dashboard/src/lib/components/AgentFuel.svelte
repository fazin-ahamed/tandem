<!-- SPDX-License-Identifier: AGPL-3.0-only
     "Agent fuel": this month, each agent's tube fills with the share of its run you were there for. With a plan typed in
     on the Agents page, the month's spend is spread over those productive hours. -->
<script lang="ts">
  import { createQuery } from '@tanstack/svelte-query';
  import { agentRows } from '#lib/agents.ts';
  import { duration } from '#lib/format.ts';
  import { money, perHour, plans } from '#lib/plans.svelte.ts';
  import { monthBreakdown } from '#lib/queries.ts';
  import AgentMark from './AgentMark.svelte';

  const month = createQuery(() => monthBreakdown());

  const all = $derived(month.data ? agentRows(month.data) : []);
  const rows = $derived(all.slice(0, 4));
  // Counted time is split between agents, so these add up without counting an hour twice.
  const productive = $derived(all.reduce((sum, r) => sum + r.withYou, 0));
  const spend = $derived(all.reduce((sum, r) => sum + (plans[r.id]?.price ?? 0), 0));
  const priced = $derived(all.some((r) => plans[r.id]));
  const rate = $derived(perHour(spend, productive));
  const fill = (share: number | null) => Math.round((share ?? 0) * 100);
</script>

<section class="card fuel" aria-labelledby="fuel-title">
  <div class="card-head">
    <div>
      <h2 id="fuel-title">Agent fuel</h2>
      <p class="rule">Per plan, this month</p>
    </div>
    <a class="pill pill--small" href="/agents">{priced ? 'Edit plans' : 'Add plans'}</a>
  </div>

  {#if month.data && !rows.length}
    <p class="empty">No agent runs this month yet. <a href="/settings?section=devices">Connect an agent</a></p>
  {:else}
    <div class="tank" style:--tubes={Math.max(rows.length, 1)}>
      <div class="tank-caps">
        {#each rows as row (row.id)}
          {@const plan = plans[row.id]}
          <div class="tank-cap agent-tile is-{row.material}" title={row.name}>
            <AgentMark material={row.material} name={row.name} />
            <small>{plan ? `${plan.tier} ${plan.price ? money(plan.price) : ''}`.trim() : row.name}</small>
          </div>
        {/each}
      </div>
      <div class="agent-rail" aria-hidden="true"><i></i><i></i></div>
      <div class="tank-tubes">
        {#each rows as row (row.id)}
          <div class="tank-tube" role="img" aria-label="{row.name}: {fill(row.share)}% of its run with you">
            <i class:is-low={fill(row.share) < 18} style:height="{fill(row.share)}%"><b>{fill(row.share)}%</b></i>
          </div>
        {/each}
        {#if !month.data}<div class="tank-tube"></div>{/if}
      </div>
      <div class="tank-foot">
        <div>
          <span>Productive hours</span>
          <strong>{month.data ? duration(productive) : '–'}</strong>
        </div>
        <div class="tank-rate">
          {#if priced && rate != null}
            <span>From {money(spend)} in plans</span>
            <strong>{money(rate)}<small>/h</small></strong>
          {:else}
            <span>Per productive hour</span>
            <strong class="is-quiet">{priced ? '–' : 'No plans'}</strong>
          {/if}
        </div>
      </div>
    </div>
    <ul class="tank-legend" style:--tubes={Math.max(rows.length, 1)}>
      {#each rows as row (row.id)}
        {@const plan = plans[row.id]}
        {@const each = plan ? perHour(plan.price, row.withYou) : null}
        <li>
          <strong>{row.name}</strong>
          <span>{duration(row.withYou)}</span>
          <span>{each != null ? `${money(each)}/h` : plan ? '–' : 'No plan'}</span>
        </li>
      {/each}
    </ul>
  {/if}
</section>
