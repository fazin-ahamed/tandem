<!-- SPDX-License-Identifier: AGPL-3.0-only
     A value over time on a zero baseline. Position along a common scale is the most accurately read encoding
     (Cleveland and McGill 1984), so there is one line, a light fill and no legend, and pointing at it reads out
     the exact figure. Ported from the owner's own UI library: the charting dependency is gone, the drawing is
     plain SVG that CSS stretches, and every mark you can reach is a real button. -->
<script lang="ts">
  import { niceMax, PLOT_WIDTH, trendPaths, type Box } from './geometry.ts';
  import ChartFrame from './ChartFrame.svelte';

  let {
    values,
    labels,
    label,
    format,
    height = 200,
    maxTicks = 4,
    emptyText = 'Nothing recorded yet.',
  }: {
    values: number[];
    /** One label per value, for example the day. */
    labels: string[];
    /** What is measured, for the accessible name. */
    label: string;
    format: (value: number) => string;
    /** The picture's height in pixels. */
    height?: number;
    /** How many axis names to draw, so they never run into each other on a narrow card. */
    maxTicks?: number;
    emptyText?: string;
  } = $props();

  const box: Box = $derived({ width: PLOT_WIDTH, height, left: 2, right: 2, top: 28, bottom: 0 });
  const innerWidth = $derived(box.width - box.left - box.right);
  const innerHeight = $derived(box.height - box.top - box.bottom);
  const baseline = $derived(box.top + innerHeight);
  const axis = $derived(niceMax(Math.max(0, ...values)));
  const shape = $derived(trendPaths(values, box, axis));
  const count = $derived(values.length);
  /** A band as wide as one step of the line, so a mark is easy to hit with a pointer or a thumb. */
  const band = $derived((innerWidth / Math.max(count - 1, 1) / box.width) * 100);
  const named = $derived(evenly(count, maxTicks));
  const ticks = $derived([
    { value: axis, unit: box.top },
    { value: axis / 2, unit: baseline - innerHeight / 2 },
    { value: 0, unit: baseline },
  ]);
  const rows = $derived(values.map((value, i) => ({ label: labels[i] ?? `${i + 1}`, text: format(value) })));

  const high = $derived(count ? Math.max(...values) : 0);
  const highAt = $derived(count ? values.indexOf(high) : -1);
  const summary = $derived(
    !count
      ? `${label}: no data`
      : count === 1
        ? `${label}, one reading: ${format(values[0]!)}${labels[0] ? ` on ${labels[0]}` : ''}`
        : `${label}: from ${format(values[0]!)} to ${format(values[count - 1]!)}, highest ${format(high)}${labels[highAt] ? ` on ${labels[highAt]}` : ''}`,
  );

  const from = (unit: number) => `${(unit / box.width) * 100}%`;
  const down = (unit: number) => `${(unit / box.height) * 100}%`;

  let hot = $state<number | null>(null);
  let pin = $state<number | null>(null);
  const shown = $derived(hot ?? pin);
  const readout = $derived(shown === null ? null : { at: labels[shown] ?? '', text: format(values[shown]!) });

  /** Which axis names to write: spread out, always including the first and the last. */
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

<ChartFrame caption={label} {summary} {rows} {height} empty={count === 0} {emptyText}>
  <div class="trend">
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
        {#if count > 1}
          <path class="fill" d={shape.area} />
          <path class="line" d={shape.line} vector-effect="non-scaling-stroke" />
        {/if}
      </svg>

      <div class="marks">
        {#each values as value, i (i)}
          <button
            type="button"
            class="mark"
            class:is-on={shown === i}
            style:left="{from(shape.points[i]![0])}"
            style:width="{band}%"
            aria-label="{labels[i] ?? ''}: {format(value)}"
            onpointerenter={() => (hot = i)}
            onpointerleave={() => (hot = null)}
            onfocus={() => (hot = i)}
            onblur={() => (hot = null)}
            onclick={() => (pin = pin === i ? null : i)}
            onkeydown={(e) => keys(e, i)}
          ></button>
        {/each}
        {#if shown !== null && shape.points[shown]}
          {@const point = shape.points[shown]!}
          <span class="point" aria-hidden="true" style:left="{from(point[0])}" style:top="{down(point[1])}"></span>
        {/if}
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
        <span
          class="tick"
          class:is-first={i === 0}
          class:is-last={i === count - 1}
          style:left="{from(shape.points[i]?.[0] ?? 0)}"
        >{labels[i]}</span>
      {/each}
    </div>
  </div>
</ChartFrame>

<style>
  .trend {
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
  .fill {
    fill: color-mix(in oklab, var(--brand) 18%, transparent);
  }
  .line {
    fill: none;
    stroke: var(--brand);
    stroke-width: 2.5;
    stroke-linecap: round;
    stroke-linejoin: round;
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
  .mark:hover,
  .mark.is-on {
    background: color-mix(in oklab, var(--brand) 9%, transparent);
  }
  .point {
    position: absolute;
    inline-size: 11px;
    block-size: 11px;
    transform: translate(-50%, -50%);
    border: 2px solid var(--card);
    border-radius: 50%;
    background: var(--brand);
    box-shadow: 0 0 0 1px color-mix(in oklab, var(--brand) 45%, transparent);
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
    .ink {
      animation: arrive 420ms var(--ease) both;
    }
    .tip,
    .point {
      animation: arrive 160ms var(--ease) both;
    }
    .mark {
      transition: background-color 150ms var(--ease);
    }
    @keyframes arrive {
      from {
        opacity: 0;
      }
    }
  }
</style>
