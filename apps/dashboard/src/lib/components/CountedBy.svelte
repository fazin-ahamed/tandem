<!-- SPDX-License-Identifier: AGPL-3.0-only
     Counted time by one thing at a time: agent, editor, language or system. -->
<script lang="ts">
  import { createQuery } from '@tanstack/svelte-query';
  import { api, unwrap } from '#lib/api/client.ts';
  import { dimensionTitle, partLabel, percent } from '#lib/breakdown.ts';
  import { duration } from '#lib/format.ts';
  import BarList from '#lib/ui/charts/BarList.svelte';
  import Problem from '#lib/ui/Problem.svelte';
  import Segmented from '#lib/ui/Segmented.svelte';
  import Skeleton from '#lib/ui/Skeleton.svelte';

  let { from, to }: { from: Date; to: Date } = $props();
  let by = $state('');

  const breakdown = createQuery(() => ({
    queryKey: ['breakdown', from.getTime(), to.getTime()],
    queryFn: () =>
      unwrap(api.GET('/api/v1/breakdown', { params: { query: { from: from.toISOString(), to: to.toISOString() } } })),
  }));
  const dimensions = $derived(breakdown.data?.counted ?? []);
  // Until one is picked, the first that has something to show.
  const shown = $derived(
    dimensions.find((d) => d.name === by) ?? dimensions.find((d) => d.parts.some((p) => p.state === 'reported')) ?? dimensions[0],
  );
</script>

<section class="card panel" aria-labelledby="counted-by">
  <div class="card-head">
    <h2 id="counted-by">Counted by</h2>
    {#if shown}
      <Segmented
        label="Break counted time down by"
        bind:value={() => shown.name, (next) => (by = next)}
        options={dimensions.map((d) => ({ value: d.name, label: d.name === 'os' ? 'System' : dimensionTitle(d.name) }))}
      />
    {/if}
  </div>
  <Problem error={breakdown.error} retry={() => breakdown.refetch()} />
  {#if breakdown.data && shown && breakdown.data.total_seconds != null}
    <BarList
      rows={shown.parts.map((part) => ({ id: part.state + (part.value ?? ''), label: partLabel(part, shown.name), value: part.seconds }))}
      label={dimensionTitle(shown.name)}
      of={breakdown.data.total_seconds}
      format={duration}
      formatShare={percent}
      emptyText="Nothing in this range."
    />
  {:else if breakdown.data}
    <p class="empty">No recorded time for this range.</p>
  {:else if !breakdown.error}
    <Skeleton height="8rem" />
  {/if}
</section>
