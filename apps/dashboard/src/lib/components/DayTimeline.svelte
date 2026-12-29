<!-- SPDX-License-Identifier: AGPL-3.0-only
     One day on a clock. The exact times sit in each stretch's tip. -->
<script lang="ts">
  import type { CreateQueryResult } from '@tanstack/svelte-query';
  import type { Schemas } from '#lib/api/client.ts';
  import { dayLong, duration } from '#lib/format.ts';
  import Problem from '#lib/ui/Problem.svelte';
  import Skeleton from '#lib/ui/Skeleton.svelte';
  import { frame, totals } from '#lib/timeline.ts';
  import Ribbon from './Ribbon.svelte';

  let { from, to, names, timeline }: {
    from: Date; to: Date; names: Map<string, string>; timeline: CreateQueryResult<Schemas['Timeline']>;
  } = $props();

  const segments = $derived(timeline.data?.segments ?? []);
  const view = $derived(frame(segments, from.getTime(), to.getTime()));
  const sums = $derived(totals(segments));
  // Read the clock again whenever new data arrives, so the marker moves with it.
  const now = $derived((timeline.dataUpdatedAt, Date.now()));
</script>

<section class="card on-dark timeline" aria-labelledby="timeline-title">
  <div class="card-head">
    <div>
      <h2 id="timeline-title">Timeline</h2>
      <p class="rule">{dayLong.format(from)}</p>
    </div>
    <p class="timeline-total">{#if timeline.data}{duration(sums.counted)} <small>counted</small>{/if}</p>
  </div>
  <Problem error={timeline.error} retry={() => timeline.refetch()} />
  {#if timeline.data}
    <Ribbon {segments} {view} {names} now={now < to.getTime() ? now : null} />
    <div class="legend">
      <span class="key">You</span>
      <span class="key key--tandem">With your agent</span>
      <span class="key key--solo">Agent outside project credit</span>
      {#if !segments.length}<span>Nothing on this day.</span>{/if}
    </div>
  {:else if !timeline.error}
    <Skeleton height="9rem" />
  {/if}
</section>
