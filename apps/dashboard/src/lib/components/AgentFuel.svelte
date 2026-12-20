<!-- SPDX-License-Identifier: AGPL-3.0-only
     "Tools": this month, each agent's tube fills with the share of its run you were there for. With a plan typed in
     on the Agents page, the month's spend is spread over those productive hours. -->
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
  // Counted time is split between agents, so these add up without counting an hour twice.
  const productive = $derived(all.reduce((sum, r) => sum + r.withYou, 0));
  const limits = createQuery(()=>({...toolLimits(),enabled:all.some(r => supportsPlan(r.id))}));
  const snapshot = (id: string) => supportsPlan(id) ? limits.data?.find(item => item.tool === (id === 'claude' ? 'claude-code' : id)) : undefined;
  const detected = (id: string) => tierName(snapshot(id)?.tier);
  const paid = $derived(all.filter(r=>supportsPlan(r.id) && plans[r.id]));
  const spend = $derived(paid.reduce((sum,r)=>sum+plans[r.id].price,0));
  let active = $state<string|null>(null);
  const current = $derived(rows.find(r=>r.id===active));
  const today = new Date();
  const monthQuery = '&range=custom&from=' + ymd(new Date(today.getFullYear(), today.getMonth(), 1)) + '&to=' + ymd(today);
  const details = (id: string) => '/agents?tool=' + encodeURIComponent(id) + monthQuery + '#tool-' + encodeURIComponent(id);
  const fill = (share: number | null) => Math.round((share ?? 0) * 100);
</script>

<section class="card fuel" aria-labelledby="fuel-title">
  <div class="card-head">
    <div>
      <h2 id="fuel-title">Tools</h2>
      <p class="rule">Time together · This month</p>
    </div>

  </div>

  {#if month.data && !rows.length}
    <p class="empty">No agent runs this month yet. <a href="/agents">View tools</a> · <a href="/settings?section=devices">Connect an agent</a></p>
  {:else}
    <div class="tank" role="group" aria-label="Tool details" onpointerleave={e=>{if(e.pointerType==='mouse')active=null}} onfocusout={e=>{if(!e.currentTarget.contains(e.relatedTarget as Node)) active=null;}} style:--tubes={Math.max(rows.length, 1)}>
      <div class="tank-caps">
        {#each rows as row (row.id)}
          {@const plan = supportsPlan(row.id) ? plans[row.id] : null}
          <button type="button" class="tank-cap agent-tile is-{row.material}" aria-label={row.name} aria-expanded={active===row.id}
            onpointerenter={e=>{if(e.pointerType==='mouse')active=row.id}} onclick={()=>active=row.id} onkeydown={e=>{if(e.key==='Escape')active=null;}}>
            <AgentMark material={row.material} name={row.name} />
            <small>{detected(row.id) || (plan ? `${plan.tier} ${plan.price ? money(plan.price) : ''}`.trim() : row.name)}</small>
          </button>
        {/each}
      </div>
      {#if current}
        {#key current.id}
          <div class="tool-preview">
            <div class="card-head"><strong>{current.name}</strong><button aria-label="Close details" onclick={()=>active=null}>×</button></div>
            <p>{duration(current.ran)} running · {duration(current.withYou)} together</p>
            <UsageLimits snapshot={snapshot(current.id)} />
            <a class="pill pill--small" href={details(current.id)}>More details ↗</a>
          </div>
        {/key}
      {/if}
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
          <span>With you</span>
          <strong>{month.data ? duration(productive) : '–'}</strong>
        </div>
        <div class="tank-rate">
          {#if paid.length}<span>Monthly plans</span><strong>{money(spend)}</strong>
          {:else}<span>Tools used</span><strong>{all.length}</strong>{/if}
        </div>
      </div>
    </div>
    <ul class="tank-legend" style:--tubes={Math.max(rows.length, 1)}>
      {#each rows as row (row.id)}
        {@const plan = supportsPlan(row.id) ? plans[row.id] : null}
        {@const each = plan ? perHour(plan.price, row.withYou) : null}
        <li>
          <a href={details(row.id)}><strong>{row.name}</strong></a>
          <span>{duration(row.withYou)}</span>
          {#if plan}<span>{each != null ? `${money(each)}/h` : money(plan.price)+'/mo'}</span>{/if}
        </li>
      {/each}
    </ul>
  {/if}
</section>

<style>
.tank {position:relative;overflow:visible;border-radius:10px}
.tank-cap {transition:transform .2s ease,box-shadow .2s ease}
.tank-cap:is(:hover,:focus-visible,[aria-expanded=true]) {transform:translateY(-8px);box-shadow:0 6px 16px #0006,inset 0 1px #fff5}
.tool-preview {position:absolute;z-index:3;inset:4.2rem .6rem auto;display:grid;gap:.35rem;background:#191a19f7;padding:.9rem 1rem;border:1px solid #ffffff25;border-radius:12px;box-shadow:0 12px 32px #0009;animation:reveal .22s ease-out}
.tool-preview p {font-size:.82rem;color:var(--muted)}
.tool-preview .pill {justify-self:start;margin-top:.3rem}
.tool-preview button {font-size:1.3rem;padding:0 .4rem}
.tank-legend a:hover {text-decoration:underline}
@keyframes reveal {from{opacity:0;transform:translateY(-10px);clip-path:inset(0 0 80% 0 round 12px)} to{opacity:1;transform:none;clip-path:inset(0 round 12px)}}
@media(prefers-reduced-motion:reduce){.tool-preview{animation:none}.tank-cap{transition:none}}
</style>
