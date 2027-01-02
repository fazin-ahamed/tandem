<!-- SPDX-License-Identifier: AGPL-3.0-only
     One day of the Sessions page: its stream, and a name under it for each session. Pressing either opens the session
     right here, under its day. A past day with nothing on it is a thin line of calm water. In furry mode the stream is smooth hills. -->
<script lang="ts">
  import type { Snippet } from 'svelte';
  import { MediaQuery } from 'svelte/reactivity';
  import { ribbon, shadowed, stretches } from '#lib/dots.ts';
  import { busy, soften } from '#lib/bands.ts';
  import { clockTime, duration } from '#lib/format.ts';
  import { furry } from '#lib/furry.svelte.ts';
  import { keyOf, kind, sessionActivity } from '#lib/session-list.ts';
  import { piecesOf, runs, type Segment, type Session } from '#lib/timeline.ts';
  import Bands from './Bands.svelte';
  import Mark from './Mark.svelte';
  import Pal from './Pal.svelte';
  import Water from './Water.svelte';

  let { title, date, view, sessions, segments, now = null, names, lit, open, onpick, children }: {
    title: string; date: string; view: [number, number]; sessions: Session[]; segments: Segment[]; now?: number | null;
    names: Map<string, string>; lit: (session: Session) => boolean; open: string | null; onpick: (key: string) => void; children: Snippet<[Session]>;
  } = $props();

  const phone = new MediaQuery('(max-width: 47.99rem)');
  const cell = $derived(phone.current ? 6 : 7);
  const lanes = $derived(phone.current ? { top: 12, thick: 32, overlap: 14 } : { top: 15, thick: 42, overlap: 18 });
  const at = (ms: number) => ((ms - view[0]) / (view[1] - view[0])) * 100;
  const name = (s: Session) => names.get(s.project) ?? 'Project';
  const range = (s: Session) => `${clockTime.format(s.start)} to ${clockTime.format(s.end)}`;

  // First to last, so the names run the same way as the water above them.
  const all = $derived([...sessions].sort((a, b) => a.start - b.start));
  const seen = $derived(all.filter(lit));
  // Today keeps its full height from the first minute: the two of them are on it.
  const calm = $derived(!all.length && now === null);
  const opened = $derived(seen.find((s) => keyOf(s) === open) ?? null);
  const counted = $derived(sessions.reduce((sum, s) => sum + s.counted, 0));
  const bright = $derived((opened ? [opened] : seen).flatMap((s) => piecesOf(s, segments)));
  const awake = $derived(now !== null && segments.some((s) => s.kind !== 'agent_alone' && s.end_ms > now - 10 * 60_000));

  let water = $state<Water>();
  let pointed = $state<string | null>(null);
  const tip = $derived(seen.find((s) => keyOf(s) === pointed) ?? null);

  function dots(width: number, height: number) {
    const lane = (from: Segment[], other: Segment['kind']) =>
      stretches(runs(from.filter((s) => s.kind !== other), (view[1] - view[0]) / 400), view, width);
    const draw = (from: Segment[]) => ribbon(lane(from, 'agent_alone'), lane(from, 'you'), lanes, width, height, cell);
    return bright.length === segments.length ? draw(segments) : shadowed(draw(segments), draw(bright));
  }
  const bands = (from: Segment[]) => (width: number) => soften(busy(from, view, Math.round(width / 6)));
</script>

<section class="day" class:day--calm={calm} aria-label={title}>
  <header class="day-when">
    <h2>{title}</h2>
    {#if all.length}<p><strong>{duration(counted)}</strong> counted</p>{/if}
    {#if date}<p class="day-date">{date}</p>{/if}
  </header>
  <div class="day-main">
    <!-- The names below do the same for the keyboard and for screen readers. -->
    <!-- svelte-ignore a11y_no_static_element_interactions -->
    <div class="day-water" aria-hidden="true" style:height="{calm ? 26 : lanes.thick * 2 - lanes.overlap + lanes.top * 2}px" onpointerdown={(event) => water?.touch(event)}>
      {#if furry.on}<Bands whole bands={bands(bright)} behind={bright.length === segments.length ? undefined : bands(segments)} mark={now === null ? null : at(now) / 100} />
      {:else}<Water bind:this={water} {dots} {cell} />{/if}
      {#each seen as s (keyOf(s))}
        <!-- svelte-ignore a11y_click_events_have_key_events -->
        <span class="reach" class:is-on={pointed === keyOf(s) || opened === s} style:left="{at(s.start)}%" style:width="{at(s.end) - at(s.start)}%" onpointerenter={() => (pointed = keyOf(s))} onpointerleave={() => (pointed = null)} onclick={() => onpick(keyOf(s))}></span>
      {/each}
      {#if now !== null && !furry.on}<span class="day-pals" style:--at="{at(now)}%"><Pal who="you" asleep={!awake} /><Pal who="agent" /></span>{/if}
      {#if tip && !opened}<div class="tip" style:--at="{at((tip.start + tip.end) / 2)}%"><b>{name(tip)}, {duration(tip.counted || tip.alone)}</b>{range(tip)}</div>{/if}
    </div>
    {#if seen.length}
      <ul class="visits">
        {#each seen as s (keyOf(s))}
          <li><button type="button" class="visit" class:is-on={pointed === keyOf(s)} aria-expanded={opened === s} onclick={() => onpick(keyOf(s))} onpointerenter={() => (pointed = keyOf(s))} onpointerleave={() => (pointed = null)}>
            <Mark you={s.counted > 0} agent={s.withAgent > 0 || !s.counted} /><strong>{name(s)}</strong>
            <span>{duration(s.counted || s.alone)}{#if kind(s) === 'alone'}<span class="sr-only"> not counted</span>{/if}</span>
            <span class="sr-only">, {range(s)}, {sessionActivity(s)}</span>
          </button></li>
        {/each}
      </ul>
    {/if}
    {#if opened}{@render children(opened)}{/if}
  </div>
</section>
