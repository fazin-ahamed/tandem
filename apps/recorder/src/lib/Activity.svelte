<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<!-- Minutes in each hour of the day. Choosing an hour reads it out. -->
<script lang="ts">
  import { clock, dur, hourly, type State } from './widget.ts';

  let { state: snapshot }: { state: State } = $props();
  const hours = $derived(hourly(snapshot));
  let selected = $state<number | null>(null);
  const current = $derived(hours.findIndex((h) => h.start <= snapshot.now_ms && h.end > snapshot.now_ms));
  const hour = $derived(hours[selected ?? current]);
  const describe = (h: (typeof hours)[number]) =>
    `${clock(h.start)} · ${dur(h.you + h.with_agent)} counted · ${dur(h.with_agent)} with agent · ${dur(h.agent_alone)} agent alone`;
  const short = (h: (typeof hours)[number]) => `${clock(h.start)} · ${dur(h.you + h.with_agent)}`;
</script>

<section class="card hours" aria-labelledby="hours-title">
  <header class="card-head">
    <h2 id="hours-title">By hour</h2>
    <p class="num" aria-live="polite">{hour ? short(hour) : 'Pick an hour'}</p>
  </header>
  <div class="bars">
    {#each hours as h, i (h.start)}
      <button class:current={i === current} aria-label={describe(h)} title={describe(h)} aria-pressed={selected === i} onclick={() => (selected = selected === i ? null : i)}>
        <span class="bar">
          <i class="alone" style:height="{(100 * h.agent_alone) / (h.end - h.start)}%"></i>
          <i class="with" style:height="{(100 * h.with_agent) / (h.end - h.start)}%"></i>
          <i class="you" style:height="{(100 * h.you) / (h.end - h.start)}%"></i>
        </span>
      </button>
    {/each}
  </div>
  <div class="axis" aria-hidden="true">
    {#each hours as h, i (h.start)}<span>{i % 6 === 0 ? String(new Date(h.start).getHours()).padStart(2, '0') : ''}</span>{/each}
  </div>
</section>
