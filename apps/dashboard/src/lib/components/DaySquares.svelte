<!-- SPDX-License-Identifier: AGPL-3.0-only
     One day in a phone's width: its three figures over two lanes of half-hour squares, you and your agent. -->
<script lang="ts">
  import { createQuery } from '@tanstack/svelte-query';
  import { api, unwrap } from '#lib/api/client.ts';
  import { dayLong, duration } from '#lib/format.ts';
  import { frame, slots, totals } from '#lib/timeline.ts';
  import { edgeParam } from '#lib/week.ts';

  let { from, to }: { from: Date; to: Date } = $props();

  const HOUR = 3_600_000;
  const edges = $derived(edgeParam([from, to]));
  // The same read as the full timeline, so both share it.
  const timeline = createQuery(() => ({
    queryKey: ['overview', 'timeline', edges],
    queryFn: () => unwrap(api.GET('/api/v1/timeline', { params: { query: { edges } } })),
    refetchInterval: 60_000,
  }));
  const segments = $derived(timeline.data?.segments ?? []);
  // At least twelve hours, so a short day still reads as a day.
  const view = $derived.by((): [number, number] => {
    const [start, end] = segments.length ? frame(segments, from.getTime(), to.getTime()) : [from.getTime() + 8 * HOUR, from.getTime() + 20 * HOUR];
    const wide = Math.max(end, Math.min(to.getTime(), start + 12 * HOUR));
    return [Math.max(from.getTime(), wide - Math.max(12 * HOUR, end - start)), wide];
  });
  const cells = $derived(slots(segments, view));
  const sums = $derived(totals(segments));
  const now = $derived((timeline.dataUpdatedAt, Date.now()));
  const marker = $derived(now >= view[0] && now < view[1] ? ((now - view[0]) / (view[1] - view[0])) * 100 : null);
  const hour = new Intl.DateTimeFormat(undefined, { hour: 'numeric' });
  const labels = $derived.by(() => {
    const span = view[1] - view[0];
    const step = Math.max(2, Math.ceil(span / HOUR / 4)) * HOUR;
    const out = [];
    for (let at = view[0]; at < view[1]; at += step) out.push({ at, left: ((at - view[0]) / span) * 100 });
    return out;
  });
</script>

<section class="card day-squares" aria-label="Day at a glance, {dayLong.format(from)}">
  <dl class="day-figures">
    <div><dt>Counted</dt><dd>{timeline.data ? duration(sums.counted) : '–'}</dd></div>
    <div><dt>With agent</dt><dd class="is-agent">{timeline.data ? duration(sums.withAgent) : '–'}</dd></div>
    <div><dt>Agent alone</dt><dd class="is-quiet">{timeline.data ? duration(sums.alone) : '–'}</dd></div>
  </dl>
  <div class="square-lanes" aria-hidden="true" style:--cells={cells.length}>
    <span class="lane-name">You</span>
    <span class="square-row">{#each cells as cell (cell.start)}<i class:is-on={cell.you}></i>{/each}</span>
    <span class="lane-name">Agent</span>
    <span class="square-row">{#each cells as cell (cell.start)}<i class:is-with={cell.agent === 'with'} class:is-alone={cell.agent === 'alone'}></i>{/each}</span>
    <span></span>
    <span class="square-hours">
      {#each labels as label (label.at)}<span style:left="{label.left}%">{hour.format(label.at)}</span>{/each}
      {#if marker !== null}<b class="square-now" style:left="{marker}%"></b>{/if}
    </span>
  </div>
  <p class="legend">
    <span class="key">You</span><span class="key key--tandem">Agent with you</span><span class="key key--solo">Alone</span><span>1 square = 30 min</span>
  </p>
</section>
