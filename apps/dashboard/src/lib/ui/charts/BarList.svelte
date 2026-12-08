<!-- SPDX-License-Identifier: AGPL-3.0-only
     Categories compared on one zero baseline: the bar length is what the eye reads, the number is printed beside
     it and the label sits on the bar, so there is no legend to decode and nothing rests on colour alone. Ported
     from the owner's own UI library, rebuilt as plain HTML with Tandem's tokens. -->
<script lang="ts">
  let {
    rows,
    label,
    of,
    format,
    formatShare,
    emptyText = 'Nothing recorded yet.',
  }: {
    rows: { id: string; label: string; value: number; href?: string }[];
    /** What is being ranked, for the accessible name. */
    label: string;
    /**
     * The value that fills a track and the denominator for the share printed after each value. Without it the
     * longest bar fills the track and no share is printed.
     */
    of?: number;
    format: (value: number) => string;
    /** Required when `of` is given, so percent formatting stays in the page's locale helper. */
    formatShare?: (fraction: number) => string;
    emptyText?: string;
  } = $props();

  const full = $derived(of && of > 0 ? of : Math.max(1e-9, ...rows.map((row) => row.value)));
  const top = $derived(rows.length ? Math.max(...rows.map((row) => row.value)) : 0);
  const summary = $derived(
    rows.length
      ? `${label}: ${rows.length} entries, ${format(top)} at the most`
      : `${label}: no data`,
  );

  /** A real but tiny count still shows a sliver, so a bar is never mistaken for an empty track. */
  function width(value: number) {
    const fraction = Math.min(1, Math.max(0, value / full));
    return Math.max(value > 0 ? 2 : 0, fraction * 100);
  }

  const share = (value: number) => (of && of > 0 && formatShare ? formatShare(value / of) : '');
</script>

<div class="barlist">
  <p class="sr-only">{summary}</p>
  {#if rows.length}
    <ul class="ranking" aria-label={label}>
      {#each rows as row, i (row.id)}
        <li class="row">
          <span class="track">
            <span class="fill" aria-hidden="true" style:--bar="{width(row.value)}%" style:--n="{i}"></span>
            <span class="name">
              {#if row.href}<a href={row.href}>{row.label}</a>{:else}{row.label}{/if}
            </span>
          </span>
          <span class="value">
            {format(row.value)}
            {#if share(row.value)}<small>{share(row.value)}</small>{/if}
          </span>
        </li>
      {/each}
    </ul>
  {:else}
    <p class="nothing">{emptyText}</p>
  {/if}
</div>

<style>
  .barlist {
    min-inline-size: 0;
  }
  .ranking {
    display: grid;
    /* One value column for every row, so each track is as long as the next and bars compare honestly. */
    grid-template-columns: minmax(0, 1fr) auto;
    gap: 0.35rem 0.6rem;
    margin: 0;
    padding: 0;
    list-style: none;
  }
  .row {
    display: grid;
    grid-column: 1 / -1;
    grid-template-columns: subgrid;
    align-items: center;
  }
  .track {
    position: relative;
    display: flex;
    align-items: center;
    min-inline-size: 0;
    block-size: 2rem;
    border-radius: 0.6rem;
    background: var(--shell);
    box-shadow: inset 0 0 0 1px var(--line);
    overflow: hidden;
  }
  .fill {
    position: absolute;
    inset-block: 0;
    inset-inline-start: 0;
    inline-size: var(--bar, 0%);
    border-inline-end: 2px solid var(--brand);
    background: linear-gradient(90deg, var(--brand-soft), var(--brand-pale));
  }
  .name {
    position: relative;
    padding-inline: 0.55rem;
    min-inline-size: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    color: var(--ink);
    font-size: 0.86rem;
    font-weight: 600;
  }
  .value {
    text-align: end;
    color: var(--ink);
    font-size: 0.86rem;
    font-weight: 700;
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }
  .value small {
    margin-inline-start: 0.3rem;
    color: var(--muted);
    font-weight: 500;
  }
  .nothing {
    padding: 0.9rem 1rem;
    border: 1px dashed var(--line-strong);
    border-radius: 0.85rem;
    background: repeating-linear-gradient(135deg, var(--line) 0 5px, var(--shell) 5px 10px);
    color: var(--muted);
    font-size: 0.86rem;
    text-align: center;
  }
  a {
    color: inherit;
    text-decoration: underline;
    text-underline-offset: 0.2em;
  }
  @media (prefers-reduced-motion: no-preference) {
    .fill {
      transform-origin: left;
      animation: grow 420ms var(--ease) both;
      animation-delay: calc(min(var(--n, 0), 8) * 45ms);
    }
    @keyframes grow {
      from {
        transform: scaleX(0);
      }
    }
  }
</style>
