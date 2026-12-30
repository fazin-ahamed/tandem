<!-- SPDX-License-Identifier: AGPL-3.0-only
     The counted time and the commits of the same days, one above the other. -->
<script lang="ts">
  import type { Schemas } from '#lib/api/client.ts';
  import { monthDay } from '#lib/format.ts';
  import { beside, count, localDate, time } from '#lib/review.ts';

  let { days, code }: { days: Schemas['SentDay'][]; code: Schemas['CodeDay'][] } = $props();
  const rows = $derived(beside(days, code));
  const most = $derived(Math.max(1, ...rows.map((r) => r.you + r.with)));
  const top = $derived(Math.max(1, ...rows.map((r) => r.commits)));
  let at = $state(-1);
  const shown = $derived(rows[at]);
  const day = (ymd: string) => monthDay.format(localDate(ymd));
</script>

<figure>
  <p class="legend read">
    {#if shown}
      <strong>{day(shown.date)}</strong><span>{time(shown.you + shown.with)} counted</span><span>{count(shown.commits, 'commit')}</span><span>{shown.arrived} reached GitHub</span>
    {:else}
      <span class="key">Solo</span><span class="key key--tandem">With an agent</span><span class="key key--commit">Commits</span>
    {/if}
  </p>
  <div class="plot" role="img" aria-label="Counted time and commits by day. The table below has every number." onpointerleave={() => (at = -1)} style:--n={rows.length}>
    {#each rows as r, i (r.date)}
      <div class="col" role="presentation" class:is-on={at === i} onpointerenter={() => (at = i)}>
        <div class="up"><i class="with" style:height="{(r.with / most) * 100}%"></i><i class="you" style:height="{(r.you / most) * 100}%"></i></div>
        <div class="down"><i style:height="{(r.commits / top) * 100}%"></i></div>
      </div>
    {/each}
  </div>
  <p class="ends rule"><span>{day(rows[0].date)}</span>{#if rows.length > 1}<span>{day(rows[rows.length - 1].date)}</span>{/if}</p>
  <details>
    <summary>Every day in UTC</summary>
    <table>
      <thead><tr><th>Date</th><th>Counted</th><th>Commits</th><th>Reached GitHub</th></tr></thead>
      <tbody>{#each rows.filter((r) => r.you + r.with + r.commits + r.arrived) as r (r.date)}<tr><td>{r.date}</td><td>{time(r.you + r.with)}</td><td>{r.commits}</td><td>{r.arrived}</td></tr>{/each}</tbody>
    </table>
  </details>
</figure>

<style>
  figure { margin: 0; display: grid; grid-template-columns: minmax(0, 1fr); gap: .5rem; }
  .read { min-height: 1.6rem; margin: 0; }
  .key--commit::before { background: var(--ink); border-radius: 3px; }
  .plot { display: grid; grid-template-columns: repeat(var(--n), minmax(0, 1fr)); }
  .col.is-on { background: var(--shell); }
  .up, .down { display: flex; flex-direction: column; }
  .up { height: 6rem; justify-content: flex-end; gap: 2px; border-block-end: 1px solid var(--line-strong); }
  .down { height: 3rem; padding-block-start: 2px; }
  i { display: block; flex: none; max-width: 24px; width: calc(100% - 2px); margin-inline: auto; }
  .up i:first-child, .up i.with[style*='height: 0%'] + i { border-radius: 4px 4px 0 0; }
  .up i { max-height: calc(100% - 2px); }
  .you { background: var(--you); }
  .with { background: var(--with); }
  .down i { background: var(--ink); border-radius: 0 0 4px 4px; }
  .ends { display: flex; justify-content: space-between; margin: 0; }
  summary { cursor: pointer; font-weight: 600; min-height: 40px; align-content: center; }
  table { width: 100%; table-layout: fixed; font-size: .88rem; font-variant-numeric: tabular-nums; }
  th, td { padding: .5rem .2rem; text-align: end; border-block-end: 1px solid var(--line); overflow-wrap: anywhere; }
  th:first-child, td:first-child { text-align: start; }
</style>
