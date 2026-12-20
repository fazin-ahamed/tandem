<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { clock, dur, hourly, type State } from './widget.ts';
  import Kubai from './Kubai.svelte';

  let { state: snapshot }: { state: State } = $props();
  const hours = $derived(hourly(snapshot));
  let selected = $state<number | null>(null);
  const current = $derived(hours.findIndex(h => h.start <= snapshot.now_ms && h.end > snapshot.now_ms));
  const hour = $derived(hours[selected ?? current]);
  const describe = (h: typeof hours[number]) => `${clock(h.start)} · ${dur(h.you + h.with_agent)} counted · ${dur(h.with_agent)} with agent · ${dur(h.agent_alone)} agent alone`;
</script>

<section class="activity">
  <h2><Kubai name="activity" />Activity by hour</h2>
  <div class="bars">
    {#each hours as h, i (h.start)}
      <button class:current={i === current} aria-label={describe(h)} aria-pressed={selected === i}
        onclick={() => selected = selected === i ? null : i}>
        <span class="bar">
          <i style:height={100 * h.agent_alone / (h.end - h.start) + '%'}></i>
          <i style:height={100 * h.with_agent / (h.end - h.start) + '%'}></i>
          <i style:height={100 * h.you / (h.end - h.start) + '%'}></i>
        </span>
        <span class="hour">{i % 4 === 0 ? String(new Date(h.start).getHours()).padStart(2,'0') : ''}</span>
      </button>
    {/each}
  </div>
  <p aria-live="polite">{hour ? describe(hour) : 'Select an hour to inspect it'}</p>
</section>

<style>
  .activity { display: grid; gap: 15px; }
  h2 { display: flex; align-items: center; gap: 8px; margin: 0; font-size: 14px; font-weight: 550; }
  .bars { display: flex; height: clamp(108px, 20vh, 220px); }
  button { flex: 1; display: flex; flex-direction: column; min-width: 0; align-items: center; padding: 0 2px; border: none; background: none; cursor: pointer; }
  .bar { width: 100%; flex: 1; display: flex; flex-direction: column; justify-content: end; border-radius: 4px; overflow: hidden; background: #202021; }
  .bar i { background: #76767c; }
  .bar i:nth-child(2) { background: var(--agent); }
  .bar i:last-child { background: var(--you); }
  .current .bar { background: #193725; box-shadow: inset 0 0 0 1px #34744a; }
  button:hover .bar, button[aria-pressed=true] .bar { outline: 1px solid var(--agent); }
  .hour { height: 16px; margin-top: 6px; font-size: 11px; color: var(--muted); }
  p { font-size: 12px; color: var(--ink2); font-variant-numeric: tabular-nums; }
</style>
