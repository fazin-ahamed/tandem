<!-- SPDX-License-Identifier: AGPL-3.0-only
     A stretch of the clock as two streams of dots: you are the round pink pieces on top, your agent the square yellow
     ones below, and orange is where both ran at once. The two of you float where the streams end. Pointing at a piece
     says what it was. In furry mode they are smooth hills instead, as high as each part of it was busy, with what your
     agent did alone below the line. -->
<script lang="ts">
  import { MediaQuery } from 'svelte/reactivity';
  import { busy, soften } from '#lib/bands.ts';
  import { clockTime, duration, spokenDuration } from '#lib/format.ts';
  import { ribbon, stretches } from '#lib/dots.ts';
  import { furry } from '#lib/furry.svelte.ts';
  import { place, runs, ticks, totals, type Segment } from '#lib/timeline.ts';
  import Bands from './Bands.svelte';
  import Pal from './Pal.svelte';
  import Water from './Water.svelte';

  let { segments, view, now = null, names }: {
    segments: Segment[]; view: [number, number]; now?: number | null; names?: Map<string, string>;
  } = $props();

  const phone = new MediaQuery('(max-width: 47.99rem)');
  const span = $derived(view[1] - view[0]);
  const at = (ms: number) => ((ms - view[0]) / span) * 100;
  const hours = $derived(ticks(view, phone.current ? 4 : 6));
  const hour = new Intl.DateTimeFormat(undefined, { hour: 'numeric' });
  const sums = $derived(totals(segments));
  const lanes = $derived([
    { id: 'you', kinds: ['you', 'with_agent'], spoken: `You: ${spokenDuration(sums.counted)} counted, ${spokenDuration(sums.withAgent)} of it with your agent` },
    { id: 'agent', kinds: furry.on ? ['agent_alone'] : ['with_agent', 'agent_alone'], spoken: `Agent: ${spokenDuration(sums.withAgent)} with you, ${spokenDuration(sums.alone)} outside counted work` },
  ].map((lane) => ({ ...lane, runs: runs(segments.filter((s) => lane.kinds.includes(s.kind)), span / 400) })));

  const WORDS = { you: 'You', with_agent: 'You and your agent', agent_alone: 'Agent alone' } as const;
  let shown = $state<Segment | null>(null);
  let water = $state<Water>();

  // Where the streams have got to: now, or the last thing that happened on a day that's over.
  const last = $derived(Math.max(0, ...segments.map((s) => s.end_ms)));
  const head = $derived(Math.min(view[1], now ?? (last || view[0])));
  const asleep = $derived(now === null || !segments.some((s) => s.kind !== 'agent_alone' && s.end_ms > now - 10 * 60_000));

  const LANES = $derived(phone.current ? { top: 30, thick: 40, overlap: 18 } : { top: 40, thick: 54, overlap: 24 });
  let plot = $state(0);
  const cell = $derived(phone.current ? 6 : 8);
  const dots = (width: number, height: number) =>
    plot ? ribbon(stretches(lanes[0].runs, view, plot), stretches(lanes[1].runs, view, plot), LANES, width, height, cell) : [];
  const seconds = (s: Segment) => (s.end_ms - s.start_ms) / 1000;
</script>

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div class="rib" class:rib--hills={furry.on} style:--top="{LANES.top}px" style:--t="{LANES.thick}px" style:--ov="{LANES.overlap}px" onpointerdown={(event) => water?.touch(event)}>
  {#if furry.on}<Bands whole bands={(width) => soften(busy(segments, view, Math.round(width / 7)))} mark={now === null || now > view[1] ? null : at(now) / 100} />
  {:else}<Water bind:this={water} {dots} {cell} />{/if}
  <div class="rib-plot" bind:clientWidth={plot}>
  {#each lanes as lane (lane.id)}
    <div class="lane lane--{lane.id}" role="img" aria-label={lane.spoken}>
      {#each lane.runs as run (run.start)}
        <span class="run" style:left="{at(run.start)}%" style:width="{at(run.end) - at(run.start)}%">
          {#each run.segments as s (`${s.kind}-${s.project_id}-${s.start_ms}`)}
            {@const spot = place(s, [run.start, run.end])}
            <!-- svelte-ignore a11y_no_static_element_interactions -->
            <i class="seg seg--{s.kind}" style:left="{spot.left}%" style:width="{spot.width}%" onpointerenter={() => (shown = s)} onpointerleave={() => (shown = null)}></i>
          {/each}
        </span>
      {/each}
    </div>
  {/each}
  {#if !furry.on}<span class="rib-pals" style:left="{at(head)}%"><Pal who="you" {asleep} /><Pal who="agent" /></span>{/if}
  {#if shown}
    <div class="tip" style:--at="{at((shown.start_ms + shown.end_ms) / 2)}%">
      <b>{WORDS[shown.kind]}, {duration(seconds(shown))}</b>
      {#if names}{names.get(shown.project_id) ?? 'Project'}<br />{/if}
      {clockTime.format(shown.start_ms)} to {clockTime.format(shown.end_ms)}
      {#if shown.kind !== 'agent_alone' && shown.counted_ms < shown.end_ms - shown.start_ms}<br />{duration(shown.counted_ms / 1000)} of it counted{/if}
    </div>
  {/if}
  </div>
</div>
<div class="hours" aria-hidden="true">
  {#each hours as tick (tick)}<span class:is-end={tick === view[1]} style:left="{at(tick)}%">{hour.format(tick)}</span>{/each}
</div>
