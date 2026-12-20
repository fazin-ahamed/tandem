<!-- SPDX-License-Identifier: AGPL-3.0-only
     A page's title, its one line of context, the week it shows and the page's own buttons. -->
<script lang="ts">
  import { goto } from '$app/navigation';
  import { page } from '$app/state';
  import { presets, ymd } from '#lib/week.ts';
  import type { Snippet } from 'svelte';
  import { monthDay } from '#lib/format.ts';
  import { chosen, moveWeek } from '#lib/week-state.svelte.ts';
  import Icon from './Icon.svelte';

  let {
    title,
    dates,
    children,
    actions,
    compact = false,
    nav = true,
  }: { title: string; dates: Date[]; children?: Snippet; actions?: Snippet; compact?: boolean; nav?: boolean } = $props();
  const current = $derived(page.url.searchParams.get('range'));
  let dialog = $state<HTMLDialogElement>();
  let from = $derived(page.url.searchParams.get('from') ?? ymd(new Date()));
  let to = $derived(page.url.searchParams.get('to') ?? ymd(new Date()));
  function choose(el: HTMLSelectElement) {
    if (el.value === 'custom') {
      from = page.url.searchParams.get('from') ?? ymd(dates[0]);
      to = page.url.searchParams.get('to') ?? ymd(new Date());
      el.value = current === 'custom' ? 'picked' : current ?? 'w'+chosen.week;
      dialog?.showModal();
    } else if (Object.hasOwn(presets,el.value)) goto(page.url.pathname + '?range=' + el.value);
    else moveWeek(Number(el.value.replace('w',''))-chosen.week);
  }
</script>

<header class="page-head" class:compact>
  <div>
    <h1>{title}</h1>
    {#if children}<div class="page-context">{@render children()}</div>{/if}
  </div>
  {#if nav || actions}
    <div class="head-actions">
      {#if nav}
          <label class="week-picker range-picker">
            <Icon name="calendar" size={15} />
            <select aria-label="Choose time range" value={current === 'custom' ? 'picked' : current ?? 'w'+chosen.week} onchange={(e) => choose(e.currentTarget)}>
              {#if current==='custom'}<option value="picked" disabled>{page.url.searchParams.get('from')} – {page.url.searchParams.get('to')}</option>{/if}
              {#each Object.entries(presets) as [key,label]}<option value={key}>{label}</option>{/each}
              <option value="w0">This week</option>
              <option value="w1">Last week</option>
              {#if chosen.week > 2}<option value={"w"+(chosen.week - 1)}>Next week</option>{/if}
              {#if chosen.week > 1}<option value={"w"+(chosen.week)}>{monthDay.format(dates[0])} – {monthDay.format(dates[6])}</option>{/if}
              {#if chosen.week > 0}<option value={"w"+(chosen.week + 1)}>Earlier week</option>{/if}
            </select>
          </label>
        {#if !current}<div class="week-nav" role="group" aria-label="Week">
          <button type="button" class="week-step" onclick={() => moveWeek(1)} aria-label="Previous week">‹</button>
          <span class="date" aria-live="polite"><Icon name="calendar" size={16} />{monthDay.format(dates[0])} to {monthDay.format(dates[6])}</span>
          <button type="button" class="week-step" onclick={() => moveWeek(-1)} disabled={chosen.week === 0} aria-label="Next week">›</button>
        </div>{/if}
      {/if}
      {#if actions}{@render actions()}{/if}
    </div>
  {/if}
</header>

<dialog bind:this={dialog} class="card panel" aria-label="Custom range">
  <form method="dialog" onsubmit={() => goto(page.url.pathname + '?range=custom&from='+from+'&to='+to)}>
    <h2>Custom range</h2>
    <label>From <input class="input" type="date" required min="1970-01-01" max={to} bind:value={from} /></label>
    <label>Through <input class="input" type="date" required min={from} max={ymd(new Date())} bind:value={to} /></label>
    <div class="actions"><button type="button" class="pill" onclick={()=>dialog?.close()}>Cancel</button><button class="pill pill--primary">Apply</button></div>
  </form>
</dialog>
<style>
.range-picker { display:flex; position:relative; align-items:center; }
.range-picker :global(svg) { position:absolute; left:.65rem; pointer-events:none; }
select { border:1px solid var(--line-strong); border-radius:.5rem; background:var(--card); color:var(--ink); font:inherit; padding:.55rem .5rem .55rem 2rem; max-width:48vw; }
dialog { margin:auto; color:var(--ink); }
dialog:not([open]) { display:none }
dialog::backdrop { background:#0009 }
form { display:grid; gap:1rem; }
</style>
