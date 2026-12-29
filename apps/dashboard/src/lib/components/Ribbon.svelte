<!-- SPDX-License-Identifier: AGPL-3.0-only
     A stretch of the clock drawn as one line: you are the round pink pieces on top, your agent the square yellow ones
     below, and orange is where both ran at once. Pointing at a piece says what it was. -->
<script lang="ts">
  import { MediaQuery } from 'svelte/reactivity';
  import { clockTime, duration, spokenDuration } from '#lib/format.ts';
  import { place, runs, ticks, totals, type Segment } from '#lib/timeline.ts';

  let { segments, view, now = null, names, small = false }: {
    segments: Segment[]; view: [number, number]; now?: number | null; names?: Map<string, string>; small?: boolean;
  } = $props();

  const phone = new MediaQuery('(max-width: 47.99rem)');
  const span = $derived(view[1] - view[0]);
  const at = (ms: number) => ((ms - view[0]) / span) * 100;
  const hours = $derived(ticks(view, phone.current ? 4 : 6));
  const hour = new Intl.DateTimeFormat(undefined, { hour: 'numeric' });
  const sums = $derived(totals(segments));
  const lanes = $derived([
    { id: 'you', kinds: ['you', 'with_agent'], spoken: `You: ${spokenDuration(sums.counted)} counted, ${spokenDuration(sums.withAgent)} of it with your agent` },
    { id: 'agent', kinds: ['with_agent', 'agent_alone'], spoken: `Agent: ${spokenDuration(sums.withAgent)} with you, ${spokenDuration(sums.alone)} outside counted work` },
  ].map((lane) => ({ ...lane, runs: runs(segments.filter((s) => lane.kinds.includes(s.kind)), span / 400) })));

  const WORDS = { you: 'You', with_agent: 'You and your agent', agent_alone: 'Agent alone' } as const;
  let shown = $state<Segment | null>(null);
  const seconds = (s: Segment) => (s.end_ms - s.start_ms) / 1000;
</script>

<div class="rib" class:rib--small={small}>
  {#each hours as tick (tick)}<span class="grid-line" style:left="{at(tick)}%"></span>{/each}
  {#each lanes as lane (lane.id)}
    <div class="lane lane--{lane.id}" role="img" aria-label={lane.spoken}>
      {#each lane.runs as run, n (run.start)}
        <span class="run" style:left="{at(run.start)}%" style:width="{at(run.end) - at(run.start)}%" style:--n={n}>
          {#each run.segments as s (`${s.kind}-${s.project_id}-${s.start_ms}`)}
            {@const spot = place(s, [run.start, run.end])}
            <!-- svelte-ignore a11y_no_static_element_interactions -->
            <i class="seg seg--{s.kind}" style:left="{spot.left}%" style:width="{spot.width}%" onpointerenter={() => (shown = s)} onpointerleave={() => (shown = null)}></i>
          {/each}
        </span>
      {/each}
    </div>
  {/each}
  {#if now !== null && now >= view[0] && now <= view[1]}<span class="now" style:left="{at(now)}%"></span>{/if}
  {#if shown}
    <div class="tip" style:--at="{at((shown.start_ms + shown.end_ms) / 2)}%">
      <b>{WORDS[shown.kind]}, {duration(seconds(shown))}</b>
      {#if names}{names.get(shown.project_id) ?? 'Project'}<br />{/if}
      {clockTime.format(shown.start_ms)} to {clockTime.format(shown.end_ms)}
      {#if shown.kind !== 'agent_alone' && shown.counted_ms < shown.end_ms - shown.start_ms}<br />{duration(shown.counted_ms / 1000)} of it counted{/if}
    </div>
  {/if}
</div>
<div class="hours" aria-hidden="true">
  {#each hours as tick (tick)}<span class:is-end={tick === view[1]} style:left="{at(tick)}%">{hour.format(tick)}</span>{/each}
</div>
