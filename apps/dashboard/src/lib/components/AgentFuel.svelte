<!-- SPDX-License-Identifier: AGPL-3.0-only
     "Tools": this month, each agent's bottle fills with the share of its run you were there for. With a plan typed in on
     the Agents page, the month's spend is spread over those productive hours. A bottle opens to its remaining limits. -->
<script lang="ts">
  import { createQuery } from '@tanstack/svelte-query';
  import { ymd } from '#lib/week.ts';
  import { agentRows } from '#lib/agents.ts';
  import { duration } from '#lib/format.ts';
  import { money, perHour, plans, supportsPlan, tierName } from '#lib/plans.svelte.ts';
  import UsageLimits from "./UsageLimits.svelte";
  import { toolLimits, monthBreakdown } from '#lib/queries.ts';
  import AgentMark from './AgentMark.svelte';

  const month = createQuery(() => monthBreakdown());

  const all = $derived(month.data ? agentRows(month.data) : []);
  const rows = $derived(all.slice(0, 4));
  const limits = createQuery(()=>({...toolLimits(),enabled:all.some(r => supportsPlan(r.id))}));
  const snapshot = (id: string) => supportsPlan(id) ? limits.data?.find(item => item.tool === (id === 'claude' ? 'claude-code' : id)) : undefined;
  const detected = (id: string) => tierName(snapshot(id)?.tier);
  const paid = $derived(all.filter(r=>supportsPlan(r.id) && plans[r.id]));
  const spend = $derived(paid.reduce((sum,r)=>sum+plans[r.id].price,0));
  let active = $state<string|null>(null);
  const current = $derived(rows.find((r) => r.id === active));
  const today = new Date();
  const monthQuery = '&range=custom&from=' + ymd(new Date(today.getFullYear(), today.getMonth(), 1)) + '&to=' + ymd(today);
  const details = (id: string) => '/agents?tool=' + encodeURIComponent(id) + monthQuery + '#tool-' + encodeURIComponent(id);
  const fill = (share: number | null) => Math.round((share ?? 0) * 100);
</script>

<section class="card on-green fuel" aria-labelledby="fuel-title">
  <div class="card-head">
    <h2 id="fuel-title">Tools</h2>
    <a class="pill pill--small" href="/agents">All tools</a>
  </div>
  <p class="rule">How much of each run you rode along for, this month</p>

  {#if month.data && !rows.length}
    <p class="empty">No agent runs this month yet. <a href="/settings?section=devices">Connect an agent</a></p>
  {:else}
    <ul class="bottles" style:--count={Math.max(rows.length, 1)}>
      {#each rows as row (row.id)}
        {@const plan = supportsPlan(row.id) ? plans[row.id] : null}
        {@const each = plan ? perHour(plan.price, row.withYou) : null}
        <li>
          <button type="button" class="bottle-button" aria-label={row.name} aria-describedby="fuel-{row.id}" aria-expanded={active === row.id} onclick={() => (active = active === row.id ? null : row.id)}>
            <span class="bottle" aria-hidden="true">
              <i style:height="{fill(row.share)}%"></i>
              <span class="logo-tile"><AgentMark material={row.material} name={row.name} /></span>
            </span>
            <b>{fill(row.share)}%</b>
            <strong>{row.name}</strong>
            <small>{detected(row.id) || plan?.tier || ''}</small>
          </button>
          <p id="fuel-{row.id}">
            {duration(row.withYou)}<br />of {duration(row.ran)}{#if plan}<br />{each != null ? `${money(each)}/h` : `${money(plan.price)}/mo`}{/if}
          </p>
        </li>
      {/each}
      {#if !month.data}<li><span class="bottle" aria-hidden="true"></span></li>{/if}
    </ul>
    {#if current}
      <div class="tool-preview">
        <h3>{current.name}</h3>
        <UsageLimits snapshot={snapshot(current.id)} />
        <a href={details(current.id)}>More details</a>
      </div>
    {/if}
    {#if paid.length}<p class="rule tank-foot">Monthly plans <strong>{money(spend)}</strong></p>{/if}
  {/if}
</section>
