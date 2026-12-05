<!-- SPDX-License-Identifier: AGPL-3.0-only
     A small trend with no axes, for a table cell or a tile. The last value is marked. Ported from the owner's own
     UI library: same geometry, plain SVG, and the figures written out for a screen reader rather than drawn. -->
<script lang="ts">
  import { trendPaths } from './geometry.ts';

  let {
    values,
    label,
    width = 96,
    height = 28,
    format = (value: number) => String(Math.round(value)),
  }: {
    values: number[];
    /** What the line measures, for the accessible name. */
    label: string;
    width?: number;
    height?: number;
    format?: (value: number) => string;
  } = $props();

  const box = $derived({ width, height, left: 2, right: 4, top: 4, bottom: 4 });
  const axis = $derived(Math.max(1e-9, ...values));
  const shape = $derived(trendPaths(values, box, axis));
  const last = $derived(shape.points[shape.points.length - 1]);
  const named = $derived(
    values.length === 0
      ? `${label}: no data`
      : values.length === 1
        ? `${label}: one reading, ${format(values[0]!)}`
        : `${label}: ${format(values[0]!)} to ${format(values[values.length - 1]!)}, high ${format(Math.max(...values))}`,
  );
</script>

<span class="spark">
  {#if values.length}
    <svg
      class="ink"
      {width}
      {height}
      viewBox="0 0 {width} {height}"
      role="img"
      aria-label={named}
    >
      {#if values.length > 1}
        <path class="fill" d={shape.area} />
        <path class="line" d={shape.line} vector-effect="non-scaling-stroke" />
      {/if}
      {#if last}
        <circle class="head" cx={last[0]} cy={last[1]} r="2.5" />
      {/if}
    </svg>
    <table class="sr-only">
      <caption>{label}</caption>
      <tbody>
        {#each values as value, i (i)}
          <tr>
            <th scope="row">{i + 1}</th>
            <td>{format(value)}</td>
          </tr>
        {/each}
      </tbody>
    </table>
  {:else}
    <span class="nothing" aria-hidden="true"></span>
    <span class="sr-only">{label}: no data</span>
  {/if}
</span>

<style>
  .spark {
    display: inline-flex;
    align-items: center;
    max-inline-size: 100%;
  }
  .ink {
    max-inline-size: 100%;
    block-size: auto;
  }
  .fill {
    fill: color-mix(in oklab, var(--brand) 16%, transparent);
  }
  .line {
    fill: none;
    stroke: var(--brand);
    stroke-width: 1.75;
    stroke-linecap: round;
    stroke-linejoin: round;
  }
  .head {
    fill: var(--brand);
    stroke: var(--card);
    stroke-width: 1;
  }
  /* An empty sparkline says so with a flat rule, not a line of made-up values. */
  .nothing {
    inline-size: 100%;
    min-inline-size: 2rem;
    block-size: 2px;
    border-radius: 100px;
    background: repeating-linear-gradient(90deg, var(--line-strong) 0 4px, transparent 4px 8px);
  }
  @media (prefers-reduced-motion: no-preference) {
    .ink {
      animation: arrive 320ms var(--ease) both;
    }
    @keyframes arrive {
      from {
        opacity: 0;
      }
    }
  }
</style>
