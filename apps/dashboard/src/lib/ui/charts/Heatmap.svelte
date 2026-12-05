<!-- SPDX-License-Identifier: AGPL-3.0-only
     Two categories and a count in each cell, for example weekday by hour. One hue, darker means more, and the
     number is in each cell's accessible name, so colour is never the only carrier. Ported from the owner's own
     UI library: the cells are now buttons in one roving tab stop, so the grid is readable by keyboard alone. -->
<script lang="ts">
  import { heatLevel } from './geometry.ts';
  import ChartFrame from './ChartFrame.svelte';

  let {
    rowLabels,
    columnLabels,
    values,
    label,
    format,
    emptyText = 'Nothing recorded yet.',
  }: {
    rowLabels: string[];
    columnLabels: string[];
    /** values[row][column] */
    values: number[][];
    label: string;
    format: (value: number) => string;
    emptyText?: string;
  } = $props();

  type At = { r: number; c: number };

  let hot = $state<At | null>(null);
  let pin = $state<At | null>(null);
  let grid = $state<HTMLDivElement | null>(null);

  const max = $derived(rowLabels.length ? Math.max(0, ...values.flat()) : 0);
  const blank = $derived(rowLabels.length === 0 || columnLabels.length === 0);
  /** Once there are more than a handful of columns, cells are too narrow for a figure and the readout carries it. */
  const tight = $derived(columnLabels.length > 8);
  const peak = $derived(peakCell());
  const shown = $derived(pin ?? hot ?? peak ?? { r: 0, c: 0 });
  const at = $derived(cell(shown.r, shown.c));
  const summary = $derived(
    blank
      ? `${label}: no data`
      : peak
        ? `${label}: busiest is ${rowLabels[peak.r]} ${columnLabels[peak.c]} at ${format(max)}`
        : `${label}: nothing recorded`,
  );

  function cell(r: number, c: number) {
    return { row: rowLabels[r] ?? '', column: columnLabels[c] ?? '', value: values[r]?.[c] ?? 0 };
  }

  function peakCell(): At | null {
    if (max <= 0) return null;
    for (let r = 0; r < rowLabels.length; r++) {
      const c = values[r]?.indexOf(max) ?? -1;
      if (c >= 0) return { r, c };
    }
    return null;
  }

  function is(shown: At, r: number, c: number) {
    return shown.r === r && shown.c === c;
  }

  function stop(e: KeyboardEvent, r: number, c: number) {
    const moves: Record<string, [number, number]> = {
      ArrowUp: [-1, 0],
      ArrowDown: [1, 0],
      ArrowLeft: [0, -1],
      ArrowRight: [0, 1],
    };
    const [dr, dc] = moves[e.key] ?? [];
    if (dr !== undefined && dc !== undefined) {
      e.preventDefault();
      go(clamp(r + dr, rowLabels.length), clamp(c + dc, columnLabels.length));
      return;
    }
    if (e.key === 'Home' || e.key === 'End') {
      e.preventDefault();
      go(r, e.key === 'Home' ? 0 : columnLabels.length - 1);
      return;
    }
    if (e.key === 'Escape') pin = null;
    if (e.key === 'Tab') hot = null;
  }

  function go(r: number, c: number) {
    hot = { r, c };
    grid?.querySelector<HTMLButtonElement>(`[data-r="${r}"][data-c="${c}"]`)?.focus();
  }

  const clamp = (n: number, length: number) => Math.min(Math.max(n, 0), Math.max(length - 1, 0));
  const pct = (level: number) => `${Math.round(level * 100)}%`;
</script>

<ChartFrame caption={label} {summary} rows={[]} {emptyText} empty={blank}>
  <div class="heat">
    <div class="scroll" bind:this={grid}>
      <div class="grid" style:--cols="{columnLabels.length}">
        <span class="corner"></span>
        {#each columnLabels as column, c (column + c)}
          <span class="head" aria-hidden="true">{column}</span>
        {/each}
        {#each rowLabels as rowLabel, r (rowLabel + r)}
          <span class="side" aria-hidden="true">{rowLabel}</span>
          {#each columnLabels as column, c (column + c)}
            {@const value = values[r]?.[c] ?? 0}
            {@const level = heatLevel(value, max)}
            <button
              type="button"
              class="tile"
              class:is-none={level === 0}
              class:is-shown={is(shown, r, c)}
              class:is-pinned={is(pin ?? { r: -1, c: -1 }, r, c)}
              class:is-deep={level >= 0.6}
              style:--level={pct(level)}
              data-r={r}
              data-c={c}
              tabindex={is(shown, r, c) ? 0 : -1}
              aria-label="{rowLabel} {column}: {format(value)}"
              onpointerenter={() => (hot = { r, c })}
              onfocus={() => (hot = { r, c })}
              onclick={() => (pin = is(pin ?? { r: -1, c: -1 }, r, c) ? null : { r, c })}
              onkeydown={(e) => stop(e, r, c)}
            >{!tight && value ? format(value) : ''}</button>
          {/each}
        {/each}
      </div>
    </div>

    <p class="readout" aria-hidden="true">
      <span class="readout-key">{at.row} {at.column}</span>
      <b>{format(at.value)}</b>
      {#if pin}<span class="readout-note">kept</span>{/if}
    </p>

    <p class="scale" aria-hidden="true">
      <span>quiet</span>
      {#each [0.12, 0.35, 0.6, 0.8, 1] as level (level)}
        <i class="swatch" style:--level={pct(level)}></i>
      {/each}
      <span>busy</span>
      <span class="scale-none"></span>
      <span>none</span>
    </p>

    <!-- A table ignores a 1px width, so its wrapper is what stays hidden. -->
    <div class="sr-only">
    <table>
      <caption>{label}</caption>
      <thead>
        <tr>
          <th></th>
          {#each columnLabels as column (column)}<th scope="col">{column}</th>{/each}
        </tr>
      </thead>
      <tbody>
        {#each rowLabels as rowLabel, r (rowLabel)}
          <tr>
            <th scope="row">{rowLabel}</th>
            {#each columnLabels as column, c (column)}
              <td>{format(values[r]?.[c] ?? 0)}</td>
            {/each}
          </tr>
        {/each}
      </tbody>
    </table>
    </div>
  </div>
</ChartFrame>

<style>
  .heat {
    display: grid;
    gap: 0.5rem;
  }
  .scroll {
    overflow-x: auto;
    padding-block-end: 0.25rem;
    scrollbar-width: thin;
  }
  .grid {
    display: grid;
    grid-template-columns: auto repeat(var(--cols, 1), minmax(1.5rem, 1fr));
    gap: 3px;
    min-inline-size: max-content;
  }
  .corner,
  .side {
    position: sticky;
    inset-inline-start: 0;
    z-index: 1;
    display: flex;
    align-items: center;
    background: var(--card);
    color: var(--muted);
    font-size: 0.72rem;
    font-weight: 600;
    padding-inline-end: 0.4rem;
    white-space: nowrap;
  }
  .head {
    color: var(--muted);
    font-size: 0.66rem;
    font-variant-numeric: tabular-nums;
    text-align: center;
    white-space: nowrap;
  }
  .tile {
    display: grid;
    place-content: center;
    block-size: 1.7rem;
    border-radius: 0.4rem;
    background: color-mix(in oklab, var(--brand) var(--level, 0%), var(--shell));
    color: var(--ink);
    font-size: 0.62rem;
    font-variant-numeric: tabular-nums;
    font-weight: 600;
  }
  /* Past the halfway tint the figure turns light, which is where dark ink stops holding contrast. */
  .tile.is-deep {
    color: var(--card);
  }
  /* A cell with no count is hatched, so "nothing" is not just a pale colour. */
  .tile.is-none {
    background: repeating-linear-gradient(135deg, var(--line) 0 3px, var(--shell) 3px 6px);
  }
  .tile.is-shown {
    box-shadow: inset 0 0 0 2px var(--card), 0 0 0 2px var(--brand);
  }
  .tile.is-pinned {
    box-shadow: inset 0 0 0 2px var(--card), 0 0 0 2px var(--agent-edge);
  }
  .readout {
    display: flex;
    align-items: center;
    gap: 0.45rem;
    min-block-size: 1.4rem;
    color: var(--muted);
    font-size: 0.82rem;
  }
  .readout b {
    color: var(--ink);
    font-weight: 600;
    font-variant-numeric: tabular-nums;
  }
  .readout-key {
    font-weight: 600;
  }
  .readout-note {
    padding-inline: 0.4rem;
    border-radius: 100px;
    background: var(--sun);
    color: var(--sun-ink);
    font-size: 0.7rem;
    font-weight: 700;
  }
  .scale {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0.25rem 0.35rem;
    color: var(--muted);
    font-size: 0.72rem;
  }
  .swatch {
    inline-size: 0.9rem;
    block-size: 0.9rem;
    border-radius: 0.25rem;
    background: color-mix(in oklab, var(--brand) var(--level, 0%), var(--shell));
  }
  .scale-none {
    margin-inline-start: 0.35rem;
    inline-size: 0.9rem;
    block-size: 0.9rem;
    border-radius: 0.25rem;
    background: repeating-linear-gradient(135deg, var(--line) 0 3px, var(--shell) 3px 6px);
  }
  @media (prefers-reduced-motion: no-preference) {
    .tile,
    .swatch {
      transition: box-shadow 150ms var(--ease);
    }
  }
</style>
