<!-- SPDX-License-Identifier: AGPL-3.0-only
     "Tools": this month, a pond for each agent. How full it is compares how long each ran, and the orange is the part
     you were there for. With a plan typed in on the Agents page, the month's spend is spread over those productive
     hours. A tool opens to its remaining limits. -->
<script lang="ts">
  import { createQuery } from '@tanstack/svelte-query';
  import { ymd } from '#lib/week.ts';
  import { agentRows } from '#lib/agents.ts';
  import { duration } from '#lib/format.ts';
  import { money, perHour, plans, supportsPlan, tierName } from '#lib/plans.svelte.ts';
  import Skeleton from '#lib/ui/Skeleton.svelte';
  import UsageLimits from './UsageLimits.svelte';
  import { toolLimits, monthBreakdown } from '#lib/queries.ts';
  import AgentMark from './AgentMark.svelte';
  import Water from './Water.svelte';
  import { pond } from '#lib/dots.ts';

  const month = createQuery(() => monthBreakdown());

  const all = $derived(month.data ? agentRows(month.data) : []);
  const rows = $derived(all.slice(0, 4));
  const most = $derived(Math.max(1, ...rows.map((r) => r.ran)));
  const depth = (ran: number) => 0.24 + 0.46 * (ran / most);
  const limits = createQuery(()=>({...toolLimits(),enabled:all.some(r => supportsPlan(r.id))}));
  const snapshot = (id: string) => supportsPlan(id) ? limits.data?.find(item => item.tool === (id === 'claude' ? 'claude-code' : id)) : undefined;
  const detected = (id: string) => tierName(snapshot(id)?.tier);
  const paid = $derived(all.filter(r=>supportsPlan(r.id) && plans[r.id]));
  const spend = $derived(paid.reduce((sum,r)=>sum+plans[r.id].price,0));
  let active = $state<string|null>(null);
  const today = new Date();
  const monthQuery = '&range=custom&from=' + ymd(new Date(today.getFullYear(), today.getMonth(), 1)) + '&to=' + ymd(today);
  const details = (id: string) => '/agents?tool=' + encodeURIComponent(id) + monthQuery + '#tool-' + encodeURIComponent(id);
</script>

<section class="open fuel" aria-labelledby="fuel-title">
  <div class="card-head">
    <h2 id="fuel-title">Tools this month</h2>
    <a class="pill pill--small" href="/agents">All tools</a>
  </div>

  {#if month.data && !rows.length}
    <p class="empty">No agent runs this month yet. <a href="/settings?section=devices">Connect an agent</a></p>
  {:else if month.data}
    <ul class="tools">
      {#each rows as row (row.id)}
        {@const plan = supportsPlan(row.id) ? plans[row.id] : null}
        {@const each = plan ? perHour(plan.price, row.withYou) : null}
        {@const tier = detected(row.id) || plan?.tier}
        <li class="tool" class:is-open={active === row.id}>
          <button type="button" class="tool-button" aria-label={row.name} aria-describedby="fuel-{row.id}" aria-expanded={active === row.id} onclick={() => (active = active === row.id ? null : row.id)}>
            <strong>{row.name}{#if tier}<small>{tier}</small>{/if}</strong>
            <span class="tool-hours" id="fuel-{row.id}"><b>{duration(row.withYou)}</b> with you, of {duration(row.ran)}{#if plan}, {each != null ? `${money(each)}/h` : `${money(plan.price)}/mo`}{/if}</span>
            <span class="tool-pond" aria-hidden="true" style:--deep={depth(row.ran)}>
              <Water cell={8} dots={(width, height) => pond(depth(row.ran), row.ran ? row.withYou / row.ran : 0, width, height, 8)} />
              <span class="tool-float"><AgentMark material={row.material} name={row.name} /></span>
            </span>
          </button>
          {#if active === row.id}
            <div class="tool-preview">
              <UsageLimits snapshot={snapshot(row.id)} />
              <a href={details(row.id)}>More details</a>
            </div>
          {/if}
        </li>
      {/each}
    </ul>
    {#if paid.length}<p class="rule tank-foot">Monthly plans <strong>{money(spend)}</strong></p>{/if}
  {:else}
    <Skeleton height="14rem" />
  {/if}
</section>
