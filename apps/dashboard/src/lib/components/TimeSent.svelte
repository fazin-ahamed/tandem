<!-- SPDX-License-Identifier: AGPL-3.0-only
     A sent project's time, day by day, on the same water as the Overview. Under it, what each colour adds up to. -->
<script lang="ts">
  import type { Schemas } from '#lib/api/client.ts';
  import { picture, time, totals } from '#lib/review.ts';
  import FortnightChart from './FortnightChart.svelte';

  let { days, who = 'you' }: { days: Schemas['SentDay'][]; who?: string } = $props();
  const drawn = $derived(picture(days));
  const sum = $derived(totals(days));
  let picked = $state(-1);
</script>

<div class="time-sent">
  <FortnightChart ranged title="Day by day" {who} days={drawn.days} dates={drawn.dates} selected={picked} onpick={(i) => (picked = picked === i ? -1 : i)} />
  <p class="legend">
    <span class="key">{time(sum.you)} {who}</span>
    <span class="key key--tandem">{time(sum.with)} with an agent</span>
    {#if sum.alone}<span class="key key--solo">{time(sum.alone)} agent alone, never counted</span>{/if}
  </p>
</div>

<style>
  .legend { margin-block-start: .9rem; }
</style>
