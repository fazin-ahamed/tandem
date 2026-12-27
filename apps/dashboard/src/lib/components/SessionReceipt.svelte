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

<section class="receipt on-ivory" aria-label="Session details" id="receipt" tabindex="-1">
  <p class="eyebrow">Session details</p>
  <h2>{project}</h2>
  <p class="meta">{dayLong.format(session.start)}, {new Date(session.start).getFullYear()} · {clockTime.format(session.start)} – {clockTime.format(session.end)} · {zone}</p>
  {#if report}
    <div class="totals">
      <div>
        <p class="eyebrow">Counted human time</p>
        <strong>{exact(report.counted)}</strong>
        {#if report.direct + report.inferred === report.counted}
          <p>{exact(report.direct)} direct · {exact(report.inferred)} estimated</p>
        {:else}
          <p>The full split by evidence type is unavailable.</p>
        {/if}
      </div>
      <svg aria-hidden="true" viewBox="-56 -56 112 112">
        <circle r="46" stroke-width="10" stroke-dasharray="4 4" />
        <circle r="40" stroke-width="5" /><circle r="10" stroke-width="4" />
        {#each [0,45,90,135] as angle}
          <path d="M-40 0H-10 M10 0H40" stroke-width="3" transform={'rotate('+angle+')'}/>
        {/each}
      </svg>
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
              <span class="item" data-basis={row.basis}>{row.label}</span>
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
  .receipt { container-type:inline-size; background:var(--ground); color:var(--ink); padding:clamp(1rem,3.2vw,2.5rem); border-radius:var(--radius); overflow-wrap:anywhere; scroll-margin-top:5rem; }
  h2, h3, strong { font-family:var(--display); line-height:1.06; letter-spacing:-.04em; }
  h2 { font-size:clamp(1.7rem,5cqi,3rem); margin:.45rem 0; }
  h3 { font-size:1.4rem; margin-bottom:.45rem; }
  .meta, details p { font-size:.92rem; color:var(--muted); }
  .eyebrow, dt { font:600 .75rem/1.4 var(--mono); text-transform:uppercase; letter-spacing:.065em; }
  .totals { position:relative; display:grid; grid-template-columns: 56% 44%; margin:1.5rem 0 2rem; border:1px solid var(--ink); border-radius:1.25rem; overflow:hidden; background:#4ade80; }
  .totals > div { padding:clamp(1rem,3.2cqi,2rem); font-size:.94rem; }
  .totals p, strong { position:relative; z-index:1; }
  strong { display:block; font-size:clamp(2rem,6.6cqi,4.8rem); margin:.6rem 0; font-weight:750; }
  .machine { background:#131313; color:#f5f3de; }
  .machine strong { font-size:clamp(1.75rem,4cqi,2.8rem); }
  svg { position:absolute; width:24%; left:44%; top:50%; transform:translateY(-50%); fill:none; stroke:#105d38; opacity:.24; pointer-events:none; }
  .bar { position:relative; z-index:1; height:.5rem; border:1px solid #abc6b6; margin:.7rem 0; background:repeating-linear-gradient(120deg,#849787 0 1px,transparent 1px 4px); }
  i { display:block; height:100%; background:#4ade80; }
  .body > * { min-width:0; }
  .body { display:grid; grid-template-columns:minmax(0,1fr) minmax(13rem,24%); gap:3.3cqi; }
  aside { border-left:1px solid var(--line); padding-left:2.6cqi; }
  dt { color:var(--muted); margin-top:1rem; }
  dd { font-weight:600; font-size:.95rem; }
  dl { padding-bottom:1rem; border-bottom:1px solid var(--line); margin-bottom:1rem; }
  .filters { display:flex; flex-wrap:wrap; gap:.35rem; margin:.85rem 0; }
  button { border:1px solid var(--line-strong); border-radius:2rem; font-weight:600; font-size:.86rem; padding:.4rem .8rem; min-height:44px; }
  button[aria-pressed=true] { background:var(--ink); color:var(--ground); border-color:var(--ink); }
  summary { display:grid; align-items:center; grid-template-columns:minmax(9rem,auto) 1fr auto 1rem; gap:.75rem; padding:.9rem 0; min-height:52px; cursor:pointer; font-weight:600; }
  summary::-webkit-details-marker { display:none; }
  summary::after { all:unset; content:'+'; text-align:center; font-size:1.15rem; }
  details[open] summary::after { content:'−'; }
  details { border-top:1px solid var(--line); }
  details:last-of-type { border-bottom:1px solid var(--line); }
  .when,.length { font:.8rem/1.5 var(--mono); font-variant-numeric:tabular-nums; }
  .when { color:var(--muted); }
  .item { display:flex; gap:.5rem; align-items:baseline; }
  .item::before { content:''; flex:none; width:.6rem; height:.6rem; border:1px solid var(--agent); background:var(--agent); border-radius:2px; }
  .item[data-basis=inferred]::before { background:repeating-linear-gradient(120deg,var(--agent) 0 1px,transparent 1px 3px); }
  .item:is([data-basis=agent],[data-basis=gap],[data-basis=unclassified])::before { background:none; }
  .item[data-basis=gap]::before { border-style:dashed; }
  details p:last-child { padding:.35rem 0 1rem; }
  .foot { padding-top:.85rem; }
  @container (max-width: 53rem) {
    .body { grid-template-columns:1fr; gap:1.5rem; }
    aside { border:0; padding:0; }
    dl { display:grid; grid-template-columns:1fr 2fr; gap:.5rem; margin-top:1rem; }
    dt { margin:0; }
  }
  @container (max-width: 37rem) {
    .totals { grid-template-columns:1fr; margin:1rem 0 1.3rem; }
    svg { top:18%; left:68%; width:38%; }
    summary { grid-template-columns:1fr auto 1rem; gap:.3rem; }
    .when { grid-column:1/-1; }
    .length { max-width:6rem; }
    button { padding:.4rem .55rem; }
  }
</style>
