<!-- SPDX-License-Identifier: AGPL-3.0-only
     Counts per bucket (calls per hour, minutes per day) as columns on a zero baseline. Reaching one sets the
     others back so it can be read against the rest. Ported from the owner's own UI library: Bklit is replaced
     by plain SVG geometry from ./geometry.ts. -->
<script lang="ts">
  import { columnRects, niceMax, PLOT_WIDTH, type Box } from './geometry.ts';
  import ChartFrame from './ChartFrame.svelte';

  let {
    rows,
    label,
    format,
    height = 180,
    maxTicks = 5,
    emptyText = 'Nothing recorded yet.',
  }: {
    rows: { label: string; value: number }[];
    /** What is counted, for the accessible name. */
    label: string;
    format: (value: number) => string;
    /** The picture's height in pixels. */
    height?: number;
    /** How many bucket names to write under the columns. */
    maxTicks?: number;
    emptyText?: string;
  } = $props();

  const box: Box = $derived({ width: PLOT_WIDTH, height, left: 2, right: 2, top: 28, bottom: 0 });
  const innerWidth = $derived(box.width - box.left - box.right);
  const innerHeight = $derived(box.height - box.top - box.bottom);
  const baseline = $derived(box.top + innerHeight);
  const values = $derived(rows.map((row) => row.value));
  const count = $derived(rows.length);
  const axis = $derived(niceMax(Math.max(0, ...values)));
  const bars = $derived(columnRects(values, box, axis, 0.35));
  /** A band as wide as one column slot, so a narrow column is still easy to reach. */
  const band = $derived((innerWidth / Math.max(count, 1) / box.width) * 100);
  const ticks = $derived([
    { value: axis, unit: box.top },
    { value: axis / 2, unit: baseline - innerHeight / 2 },
    { value: 0, unit: baseline },
  ]);
  const named = $derived(evenly(count, maxTicks));
  const table = $derived(rows.map((row) => ({ label: row.label, text: format(row.value) })));

  const total = $derived(values.reduce((sum, value) => sum + (value > 0 ? value : 0), 0));
  const high = $derived(count ? Math.max(...values) : 0);
  const highAt = $derived(count ? values.indexOf(high) : -1);
  const summary = $derived(
    !count
      ? `${label}: no data`
      : `${label}: ${count} bars, ${format(total)} all together${high > 0 ? `, highest ${format(high)}${rows[highAt] ? ` at ${rows[highAt]!.label}` : ''}` : ''}`,
  );

  const from = (unit: number) => `${(unit / box.width) * 100}%`;
  const down = (unit: number) => `${(unit / box.height) * 100}%`;

  let hot = $state<number | null>(null);
  let pin = $state<number | null>(null);
  const shown = $derived(hot ?? pin);
  const readout = $derived(shown === null || !rows[shown] ? null : { at: rows[shown]!.label, text: format(values[shown]!) });

  /** Which bucket names to write: spread out, always including the first and the last. */
  function evenly(length: number, atMost: number): number[] {
    if (length <= atMost || atMost < 2) return Array.from({ length }, (_, i) => i);
    const step = (length - 1) / (atMost - 1);
    return Array.from({ length: atMost }, (_, i) => Math.round(i * step));
  }

  function keys(e: KeyboardEvent, i: number) {
    if (e.key !== 'Escape') return;
    if (pin === i) pin = null;
    hot = null;
  }
</script>

<ChartFrame caption={label} {summary} rows={table} {height} empty={count === 0} {emptyText}>
  <div class="columns">
    <div class="axis-y" aria-hidden="true">
      {#each ticks as tick (tick.value)}
        <span class="tick" style:top="{down(tick.unit)}">{format(tick.value)}</span>
      {/each}
    </div>

    <div class="plot">
      <svg class="ink" viewBox="0 0 {box.width} {box.height}" preserveAspectRatio="none" aria-hidden="true">
        {#each ticks as tick (tick.value)}
          <line
            class="grid-line"
            class:is-zero={tick.value === 0}
            x1={box.left}
            x2={box.width - box.right}
            y1={tick.unit}
            y2={tick.unit}
            vector-effect="non-scaling-stroke"
          />
        {/each}
        {#each bars as bar, i (i)}
          <rect
            class="bar"
            class:is-on={shown === i}
            class:is-quiet={shown !== null && shown !== i}
            style:--n="{i}"
            x={bar.x}
            y={bar.y}
            width={bar.width}
            height={bar.height}
            rx="3"
          />
        {/each}
      </svg>

      <div class="marks">
        {#each rows as row, i (i)}
          {@const bar = bars[i]!}
          <button
            type="button"
            class="mark"
            style:left="{from(bar.x + bar.width / 2)}"
            style:width="{band}%"
            aria-label="{row.label}: {format(row.value)}"
            onpointerenter={() => (hot = i)}
            onpointerleave={() => (hot = null)}
            onfocus={() => (hot = i)}
            onblur={() => (hot = null)}
            onclick={() => (pin = pin === i ? null : i)}
            onkeydown={(e) => keys(e, i)}
          ></button>
        {/each}
      </div>

      {#if readout}
        <p class="tip" aria-hidden="true">
          <span>{readout.at}</span>
          <b>{readout.text}</b>
        </p>
      {/if}
    </div>

    <div class="axis-x" aria-hidden="true">
      {#each named as i (i)}
        {@const bar = bars[i]}
        <span
          class="tick"
          class:is-first={i === 0}
          class:is-last={i === count - 1}
          style:left="{from(bar ? bar.x + bar.width / 2 : 0)}"
        >{rows[i]?.label}</span>
      {/each}
    </div>
  </div>
</ChartFrame>

<style>
  .columns {
    display: grid;
    grid-template-columns: 3.2rem minmax(0, 1fr);
    grid-template-rows: minmax(0, 1fr) auto;
    gap: 0 0.5rem;
    block-size: 100%;
    min-inline-size: 0;
  }
  .axis-y,
  .plot,
  .axis-x {
    position: relative;
    min-inline-size: 0;
  }
  .axis-y {
    grid-area: 1 / 1;
  }
  .plot {
    grid-area: 1 / 2;
  }
  .axis-x {
    grid-area: 2 / 2;
    block-size: 1.2rem;
  }
  .tick {
    position: absolute;
    color: var(--muted);
    font-size: 0.72rem;
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }
  .axis-y .tick {
    inset-inline-end: 0;
    transform: translateY(-50%);
  }
  .axis-x .tick {
    transform: translateX(-50%);
  }
  .axis-x .tick.is-first {
    transform: none;
  }
  .axis-x .tick.is-last {
    transform: translateX(-100%);
  }
  .ink {
    display: block;
    inline-size: 100%;
    block-size: 100%;
    overflow: visible;
  }
  .grid-line {
    stroke: var(--line);
    stroke-width: 1;
  }
  .grid-line.is-zero {
    stroke: var(--line-strong);
  }
  .bar {
    fill: color-mix(in oklab, var(--brand) 82%, var(--brand-pale));
    stroke: var(--brand);
    stroke-width: 1;
    vector-effect: non-scaling-stroke;
  }
  .bar.is-on {
    fill: var(--brand);
  }
  .bar.is-quiet {
    opacity: 0.4;
  }
  .marks {
    position: absolute;
    inset: 0;
  }
  .mark {
    position: absolute;
    inset-block: 0;
    transform: translateX(-50%);
    border-radius: 0.5rem;
    background: none;
  }
  .tip {
    position: absolute;
    inset-block-start: 0;
    inset-inline-start: 0;
    display: flex;
    align-items: center;
    gap: 0.4rem;
    max-inline-size: 100%;
    padding: 0.1rem 0.5rem;
    border: 1px solid var(--line);
    border-radius: 100px;
    background: var(--card);
    color: var(--muted);
    font-size: 0.76rem;
    line-height: 1.6;
  }
  .tip b {
    color: var(--ink);
    font-weight: 600;
    font-variant-numeric: tabular-nums;
  }
  @media (prefers-reduced-motion: no-preference) {
    .bar {
      transform-box: fill-box;
      transform-origin: bottom;
      animation: rise 460ms var(--ease) both;
      /* The first columns land before the last, so the eye follows them across. */
      animation-delay: calc(var(--n, 0) * 35ms);
    }
    .tip {
      animation: fade 160ms var(--ease) both;
    }
    .mark,
    .bar {
      transition: opacity 150ms var(--ease), fill 150ms var(--ease);
    }
    @keyframes rise {
      from {
        opacity: 0;
        transform: scaleY(0.2);
      }
    }
    @keyframes fade {
      from {
        opacity: 0;
      }
    }
  }
</style>
