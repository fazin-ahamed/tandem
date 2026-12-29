<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import type { Schemas } from '#lib/api/client.ts';
  import { clockTime, dayLong } from '#lib/format.ts';
  import { exact, receipt } from '#lib/session-receipt.ts';
  import type { Session } from '#lib/timeline.ts';

  let { session, timeline, project }: { session: Session; timeline: Schemas['Timeline']; project: string } = $props();
  const report = $derived(receipt(session, timeline.segments));
  const choices = ['All','Counted','Not counted'] as const;
  let filter = $state<typeof choices[number]>('All');
  const rows = $derived(report?.rows.filter(row => filter === 'All' || (filter === 'Counted') === (row.ms > 0)) ?? []);
  const precise = new Intl.DateTimeFormat(undefined, { hour: '2-digit', minute:'2-digit', second:'2-digit',
    fractionalSecondDigits:3, timeZoneName:'shortOffset' });
  const zone = precise.resolvedOptions().timeZone;
</script>

<section class="card receipt" aria-label="Session details" id="receipt" tabindex="-1">
  <p class="eyebrow">Session details</p>
  <h2>{project}</h2>
  <p class="meta">{dayLong.format(session.start)}, {new Date(session.start).getFullYear()} · {clockTime.format(session.start)} – {clockTime.format(session.end)} · {zone}</p>
  {#if report}
    <div class="totals on-dark">
      <div>
        <p class="eyebrow">Counted human time</p>
        <strong>{exact(report.counted)}</strong>
        {#if report.direct + report.inferred === report.counted}
          <p>{exact(report.direct)} direct · {exact(report.inferred)} estimated</p>
        {:else}
          <p>The full split by evidence type is unavailable.</p>
        {/if}
      </div>
      <div class="machine">
        <p class="eyebrow">Observed agent runtime</p>
        <strong>{exact(report.runtime)}</strong>
        {#if report.runtime}
          <div class="bar" aria-hidden="true"><i style:width={100*report.shared/report.runtime+'%'}></i></div>
          <p>{exact(report.shared)} overlapped human work. The other {exact(report.runtime-report.shared)} added no human time.</p>
        {:else}
          <p>No agent activity was recorded in this sitting.</p>
        {/if}
      </div>
    </div>

    <div class="body">
      <div>
        <h3>What happened</h3>
        <p class="meta">Open an interval for its exact times and credit.</p>
        <div class="filters" role="group" aria-label="Filter session intervals">
          {#each choices as f}
            <button type="button" aria-pressed={filter === f} onclick={() => filter = f}>{f}</button>
          {/each}
        </div>
        {#each rows as row (row.start)}
          <details>
            <summary>
              <span class="when">{clockTime.format(row.start)} – {clockTime.format(row.end)}</span>
              <span class="item" data-basis={row.basis} class:is-shared={row.agent && row.ms > 0}>{row.label}</span>
              <span class="length">{exact(row.end - row.start)}</span>
            </summary>
            <p>{precise.format(row.start)} – {precise.format(row.end)}</p>
            <p>
              {#if row.basis === 'gap'}
                No counted work or agent runtime was recorded for this project here. This gap can’t tell us whether you were away.
                <a href="/settings?section=devices">Check capture and sync</a>.
              {:else if row.basis === 'agent'}
                The agent ran without overlapping human credit on this project. Waiting adds no time.
              {:else}
                {exact(row.ms)} counted{row.basis === 'direct' ? ' from direct activity' : row.basis === 'inferred' ? ' as an estimate' : ''}.
                {#if row.ms !== row.end - row.start}The policy credited part of this interval.{/if}
                {#if row.agent}The agent ran at the same time. The overlap counts once.{/if}
              {/if}
            </p>
          </details>
        {/each}
        <p class="meta foot" aria-live="polite">Showing {rows.length} of {report.rows.length} intervals. Totals cover the whole sitting.</p>
      </div>
      <aside>
        <h3>About this figure</h3>
        <dl>
          <dt>Scope</dt><dd>One project · {exact(session.end-session.start)} elapsed</dd>
          <dt>Policy and revision</dt><dd>{timeline.policy_id ?? 'Policy unavailable'} · {timeline.revision}</dd>
          <dt>Input cutoff</dt><dd>{timeline.cutoff_ms == null ? 'Unavailable' : new Date(timeline.cutoff_ms).toLocaleString()}</dd>
          <dt>Status</dt><dd>{timeline.provisional ? 'Provisional · still updating' : 'Published'}</dd>
        </dl>
        <p class="meta">{exact(report.covered)} covered by human or agent intervals. {exact(report.gaps)} without project evidence. Weighted credit can be shorter than elapsed time.</p>
      </aside>
    </div>
  {:else}
    <p role="status">This sitting changed. Refresh the timeline to see a consistent breakdown.</p>
  {/if}
</section>

<style>
  .receipt { container-type:inline-size; padding:1.4rem 1.5rem; overflow-wrap:anywhere; scroll-margin-top:1.6rem; }
  h2 { font-size:1.25rem; margin-block:.15rem .2rem; }
  h3 { font-size:1rem; margin-block-end:.2rem; }
  .meta, .eyebrow, details p { font-size:.875rem; color:var(--muted); }
  .totals { display:grid; grid-template-columns:repeat(2,minmax(0,1fr)); margin:1.2rem 0 1.6rem; border-radius:12px; }
  .totals > div { padding:1.3rem 1.4rem; font-size:.9rem; color:var(--muted); }
  .totals strong { display:block; margin-block:.35rem .6rem; color:#fff; font-family:var(--display); font-size:clamp(1.8rem,5cqi,2.6rem); font-weight:600; line-height:1.1; letter-spacing:-.05em; word-spacing:.04em; }
  .machine { border-inline-start:1px solid var(--line); }
  .bar { height:8px; margin-block:.2rem .7rem; border-radius:3px; background:var(--alone); overflow:hidden; }
  .bar i { display:block; height:100%; background:var(--with); }
  .body > * { min-width:0; }
  .body { display:grid; grid-template-columns:minmax(0,1fr) minmax(13rem,26%); gap:2rem; }
  dt { margin-block-start:.9rem; color:var(--muted); font-size:.84rem; }
  dd { font-weight:600; font-size:.9rem; }
  dl { padding-block-end:1rem; border-block-end:1px solid var(--line); margin-block-end:1rem; }
  .filters { display:flex; width:fit-content; max-width:100%; margin:.85rem 0; padding:3px; border-radius:11px; background:var(--shell); }
  .filters button { min-height:34px; padding-inline:.8rem; border-radius:8px; color:var(--muted); font-weight:600; font-size:.875rem; }
  .filters button[aria-pressed=true] { background:var(--thumb); color:var(--ink); box-shadow:0 1px 2px #0f2a2224; }
  summary { display:grid; align-items:center; grid-template-columns:10.5rem minmax(0,1fr) auto 1rem; gap:.75rem; min-height:48px; font-weight:500; }
  details { border-block-start:1px solid var(--line); }
  details:last-of-type { border-block-end:1px solid var(--line); }
  .when, .length { font-size:.875rem; font-variant-numeric:tabular-nums; }
  .when { color:var(--muted); font-weight:400; }
  .length { font-weight:600; }
  .item { display:flex; gap:.6rem; align-items:center; }
  .item::before { content:''; flex:none; width:.7rem; height:.7rem; border-radius:50%; background:var(--you); }
  .item.is-shared::before { border-radius:50% 2px 2px 50%; background:var(--with); }
  .item[data-basis=inferred]:not(.is-shared)::before { background:var(--brand-pale); }
  .item[data-basis=agent]::before { border-radius:2px; background:var(--alone); }
  .item:is([data-basis=gap],[data-basis=unclassified])::before { background:none; box-shadow:inset 0 0 0 1.5px var(--line-strong); }
  details p:last-child { padding-block:.3rem .9rem; }
  .foot { padding-block-start:.85rem; }
  @container (max-width: 53rem) {
    .body { grid-template-columns:minmax(0,1fr); gap:1.5rem; }
    dl { display:grid; grid-template-columns:1fr 2fr; gap:.5rem; margin-block-start:.8rem; }
    dt { margin:0; }
  }
  @container (max-width: 37rem) {
    .totals { grid-template-columns:minmax(0,1fr); }
    .machine { border-inline-start:0; border-block-start:1px solid var(--line); }
    summary { grid-template-columns:minmax(0,1fr) auto 1rem; gap:.1rem .6rem; padding-block:.6rem; }
    .when { grid-column:1/-1; }
    .length { max-width:7rem; }
    .filters button { min-height:40px; }
  }
</style>
