<!-- SPDX-License-Identifier: AGPL-3.0-only
     Categories compared on one zero baseline: the bar length is what the eye reads, the number and the
     label sit over it, so there is no legend to decode and nothing rests on colour alone. Ported
     from the owner's own UI library, rebuilt as plain HTML with Tandem's tokens. -->
<script lang="ts">
  let {
    rows,
    label,
    of,
    format,
    formatShare,
    emptyText = 'Nothing recorded yet.',
    agent = false,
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
    /** An agent's time is yellow and square, yours pink and round. */
    agent?: boolean;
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
      {#each rows as row (row.id)}
        <li class="row">
          <span class="name">
            {#if row.href}<a href={row.href}>{row.label}</a>{:else}{row.label}{/if}
          </span>
          <span class="value">
            {format(row.value)}
            {#if share(row.value)}<small>{share(row.value)}</small>{/if}
          </span>
          <span class="groove" class:is-square={agent} aria-hidden="true"><span class="fill" style:--bar="{width(row.value)}%"></span></span>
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
    gap: 1.1rem;
    margin: 0;
    padding: 0;
    list-style: none;
  }
  .row {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto;
    gap: 0.4rem 0.75rem;
  }
  .groove {
    grid-column: 1 / -1;
    block-size: 10px;
    border-radius: 99px;
    background: var(--shell);
    overflow: hidden;
  }
  .fill {
    display: block;
    block-size: 100%;
    inline-size: var(--bar, 0%);
    border-radius: inherit;
    background: var(--you);
  }
  .is-square {
    border-radius: 3px;
  }
  .is-square .fill {
    background: var(--alone);
  }
  .name {
    min-inline-size: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-weight: 600;
  }
  .value {
    text-align: end;
    font-weight: 600;
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }
  .value small {
    margin-inline-start: 0.3rem;
    color: var(--muted);
    font-weight: 500;
  }
  .nothing {
    padding-block: 0.9rem;
    color: var(--muted);
    font-size: 0.9rem;
  }
  a {
    color: inherit;
    text-decoration: underline;
    text-underline-offset: 0.2em;
  }
</style>
