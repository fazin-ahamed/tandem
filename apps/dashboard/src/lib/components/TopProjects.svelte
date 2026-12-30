<!-- SPDX-License-Identifier: AGPL-3.0-only
     The week's projects, longest first. The bar compares counted time; agent time alone is written, never drawn into it. -->
<script lang="ts">
  import { duration } from '#lib/format.ts';
  import Meter from './Meter.svelte';
  import type { ProjectWeek } from '#lib/overview.ts';

  let { rows, selected, limit = 6 }: { rows: ProjectWeek[]; selected: number; limit?: number } = $props();

  const pick = (values: number[]) => (selected < 0 ? values.reduce((a, b) => a + b, 0) : values[selected]);
  const ranked = $derived(
    rows
      .map((row) => ({ id: row.id, name: row.name, counted: pick(row.counted), withAgent: pick(row.withAgent), alone: pick(row.alone) }))
      .filter((row) => row.counted || row.alone)
      .sort((a, b) => b.counted - a.counted || b.alone - a.alone),
  );
  const longest = $derived(Math.max(1, ...ranked.map((row) => row.counted)));
</script>

{#if ranked.length}
  <ul class="ranked">
    {#each ranked.slice(0, limit) as row (row.id)}
      <li>
        <a href="/projects/{row.id}">{row.name}</a>
        <span class="ranked-time">{duration(row.counted)}</span>
        {#if row.counted}<Meter zones={[{ kind: 'you', value: row.counted - row.withAgent }, { kind: 'with', value: row.withAgent }]} of={longest} />{/if}
        {#if row.alone}<small>{duration(row.alone)} agent outside project credit</small>{/if}
      </li>
    {/each}
  </ul>
  {#if ranked.length > limit}<p class="rule">{ranked.length - limit} more on the Projects page.</p>{/if}
{:else}
  <p class="empty">No recorded time for this range.</p>
{/if}
