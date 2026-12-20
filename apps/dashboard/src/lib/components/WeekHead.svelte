<!-- SPDX-License-Identifier: AGPL-3.0-only
     A page's title, its one line of context, the week it shows and the page's own buttons. -->
<script lang="ts">
  import type { Snippet } from 'svelte';
  import { monthDay } from '#lib/format.ts';
  import { chosen, moveWeek } from '#lib/week-state.svelte.ts';
  import Icon from './Icon.svelte';

  let {
    title,
    dates,
    children,
    actions,
    nav = true,
  }: { title: string; dates: Date[]; children?: Snippet; actions?: Snippet; nav?: boolean } = $props();
</script>

<header class="page-head">
  <div>
    <h1>{title}</h1>
    {#if children}<div class="page-context">{@render children()}</div>{/if}
  </div>
  {#if nav || actions}
    <div class="head-actions">
      {#if nav}
        <div class="week-nav" role="group" aria-label="Week">
          <button type="button" class="week-step" onclick={() => moveWeek(1)} aria-label="Previous week">‹</button>
          <span class="date" aria-live="polite"><Icon name="calendar" size={16} />{monthDay.format(dates[0])} to {monthDay.format(dates[6])}</span>
          <button type="button" class="week-step" onclick={() => moveWeek(-1)} disabled={chosen.week === 0} aria-label="Next week">›</button>
        </div>
      {/if}
      {#if actions}{@render actions()}{/if}
    </div>
  {/if}
</header>
