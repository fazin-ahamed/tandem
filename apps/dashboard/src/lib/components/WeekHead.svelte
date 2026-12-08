<!-- SPDX-License-Identifier: AGPL-3.0-only
     A page's title, its one line of context and the week it shows. -->
<script lang="ts">
  import type { Snippet } from 'svelte';
  import { monthDay } from '#lib/format.ts';
  import { chosen, moveWeek } from '#lib/week-state.svelte.ts';

  let { title, dates, children, nav = true }: { title: string; dates: Date[]; children?: Snippet; nav?: boolean } = $props();
</script>

<header class="page-head">
  <div>
    <h1>{title}</h1>
    {#if children}<div class="page-context">{@render children()}</div>{/if}
  </div>
  {#if nav}
    <div class="week-nav" role="group" aria-label="Week navigation">
      <button type="button" class="pill arrow" onclick={() => moveWeek(1)} aria-label="Previous week">‹</button>
      <span class="date" aria-live="polite">{monthDay.format(dates[0])} – {monthDay.format(dates[6])}</span>
      <button type="button" class="pill arrow" onclick={() => moveWeek(-1)} disabled={chosen.week === 0} aria-label="Next week">›</button>
    </div>
  {/if}
</header>
