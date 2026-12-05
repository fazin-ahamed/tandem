<!-- SPDX-License-Identifier: AGPL-3.0-only
     The breakdown of counted time and agent runtime. A secondary section under the week: it loads only when opened, and
     it never adds agent time to counted time. -->
<script lang="ts">
  import { createQuery } from '@tanstack/svelte-query';
  import { api, unwrap } from '#lib/api/client.ts';
  import { dimensionTitle, partLabel, percent, producedRows, type Dimension } from '#lib/breakdown.ts';
  import { duration } from '#lib/format.ts';
  import BarList from '#lib/ui/charts/BarList.svelte';
  import Problem from '#lib/ui/Problem.svelte';
  import Skeleton from '#lib/ui/Skeleton.svelte';

  // The chosen day, or the whole week when none is picked.
  let { dates, selected }: { dates: Date[]; selected: number } = $props();
  let open = $state(false);
  const from = $derived(selected < 0 ? dates[0] : dates[selected]);
  const to = $derived(selected < 0 ? dates[7] : dates[selected + 1]);

  const breakdown = createQuery(() => ({
    queryKey: ['breakdown', from.getTime(), to.getTime()],
    queryFn: () =>
      unwrap(api.GET('/api/v1/breakdown', { params: { query: { from: from.toISOString(), to: to.toISOString() } } })),
    enabled: open,
  }));
</script>

{#snippet parts(dimension: Dimension, total: number)}
  <p class="breakdown-head">{dimensionTitle(dimension.name)}</p>
  <BarList
    rows={dimension.parts.map((part) => ({ id: part.state + (part.value ?? ''), label: partLabel(part), value: part.seconds }))}
    label={dimensionTitle(dimension.name)}
    of={total}
    format={duration}
    formatShare={percent}
    emptyText="Nothing in this range."
  />
{/snippet}

<details class="card breakdown" ontoggle={(event) => (open = event.currentTarget.open)}>
  <summary>Breakdown by editor, language, system and agent</summary>
  <p class="breakdown-note">Each part adds up to your counted time for this range. “Not reported” means the recorder didn’t say, so nothing is guessed.</p>
  <Problem error={breakdown.error} retry={() => breakdown.refetch()} />
  {#if breakdown.data}
    {@const data = breakdown.data}
    {#if data.total_seconds == null}
      <p class="empty">No recorded time for this range.</p>
    {:else}
      <p class="breakdown-head">Counted time · {duration(data.total_seconds)}</p>
      {#each data.counted as dimension (dimension.name)}{@render parts(dimension, data.total_seconds)}{/each}
    {/if}
    <p class="breakdown-head">Agent runtime · {duration(data.agent.total_seconds)}, not added to counted time</p>
    {#each data.agent.dimensions as dimension (dimension.name)}{@render parts(dimension, data.agent.total_seconds)}{/each}
    <p class="breakdown-head">What agents produced, as their hooks reported it</p>
    <ul class="reasons">
      {#each producedRows(data.produced) as row (row.label)}
        <li class:is-missing={row.missing}><span>{row.label}</span><span>{row.value}</span></li>
      {/each}
    </ul>
    {#if data.produced.detail_expired}
      <p class="breakdown-note">Part of this range is older than the detailed records, so these may be incomplete.</p>
    {/if}
  {:else if open && !breakdown.error}
    <Skeleton height="4rem" />
  {/if}
</details>
