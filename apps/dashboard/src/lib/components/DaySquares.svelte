<!-- SPDX-License-Identifier: AGPL-3.0-only
     One day in a phone's width: its three figures over the ribbon. -->
<script lang="ts">
  import type { CreateQueryResult } from '@tanstack/svelte-query';
  import type { Schemas } from '#lib/api/client.ts';
  import { dayLong, duration } from '#lib/format.ts';
  import { frame, totals } from '#lib/timeline.ts';
  import Ribbon from './Ribbon.svelte';

  let { from, to, timeline }: {
    from: Date; to: Date; timeline: CreateQueryResult<Schemas['Timeline']>;
  } = $props();

  const HOUR = 3_600_000;
  const segments = $derived(timeline.data?.segments ?? []);
  // At least twelve hours, so a short day still reads as a day.
  const view = $derived.by((): [number, number] => {
    const [start, end] = segments.length ? frame(segments, from.getTime(), to.getTime()) : [from.getTime() + 8 * HOUR, from.getTime() + 20 * HOUR];
    const wide = Math.max(end, Math.min(to.getTime(), start + 12 * HOUR));
    return [Math.max(from.getTime(), wide - Math.max(12 * HOUR, end - start)), wide];
  });
  const sums = $derived(totals(segments));
  const now = $derived((timeline.dataUpdatedAt, Date.now()));
</script>

<section class="card on-dark day-squares" aria-label="Day at a glance, {dayLong.format(from)}">
  <dl class="day-figures">
    <div><dt>Counted</dt><dd>{timeline.data ? duration(sums.counted) : '–'}</dd></div>
    <div><dt>With agent</dt><dd>{timeline.data ? duration(sums.withAgent) : '–'}</dd></div>
    <div><dt>Agent alone</dt><dd>{timeline.data ? duration(sums.alone) : '–'}</dd></div>
  </dl>
  <Ribbon {segments} {view} now={now < to.getTime() ? now : null} small />
</section>
