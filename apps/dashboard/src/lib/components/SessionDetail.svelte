<!-- SPDX-License-Identifier: AGPL-3.0-only
     An opened session: how long it was, who was there, what the agents in that time reported, and, folded away, every
     interval behind the figure. -->
<script lang="ts">
  import { createQuery } from '@tanstack/svelte-query';
  import { agentRows } from '#lib/agents.ts';
  import { api, unwrap, type Schemas } from '#lib/api/client.ts';
  import { clockTime, duration } from '#lib/format.ts';
  import { exact, receipt } from '#lib/session-receipt.ts';
  import type { Session } from '#lib/timeline.ts';
  import Problem from '#lib/ui/Problem.svelte';
  import Skeleton from '#lib/ui/Skeleton.svelte';
  import AgentMark from './AgentMark.svelte';
  import Meter from './Meter.svelte';

  let { session, timeline, project, onclose }: { session: Session; timeline: Schemas['Timeline']; project: string; onclose: () => void } = $props();
  const report = $derived(receipt(session, timeline.segments));
  const justYou = $derived(Math.max(0, session.counted - session.withAgent));
  const whole = $derived(session.counted + session.alone);

  // What the agents reported in this time. It covers every project then, and says so.
  const span = $derived({ from: new Date(session.start).toISOString(), to: new Date(Math.max(session.end, session.start + 1000)).toISOString() });
  const withAgents = $derived(session.withAgent > 0 || session.alone > 0);
  const during = createQuery(() => ({
    queryKey: ['breakdown', 'session', span.from, span.to],
    queryFn: () => unwrap(api.GET('/api/v1/breakdown', { params: { query: span } })),
    enabled: withAgents,
  }));
  const agents = $derived(during.data ? agentRows(during.data) : []);
  const made = $derived(during.data?.produced);
  const model = $derived(during.data?.agent.dimensions.find((d) => d.name === 'model')?.parts.find((p) => p.state === 'reported')?.value);
  const compact = new Intl.NumberFormat('en', { notation: 'compact', maximumFractionDigits: 1 });
  const total = (n: number | null | undefined) => (n == null ? null : compact.format(n));
  const lines = (sign: string, n: number | null | undefined) => (n == null ? null : sign + compact.format(n));
  // Only what was reported. A missing figure is left out, not shown as nothing.
  const pair = (a: string | null, one: string, b: string | null, two: string) => [a && `${a} ${one}`.trim(), b && `${b} ${two}`.trim()].filter(Boolean).join(', ');
  const facts = $derived(
    [
      ['Model', model ?? ''],
      ['Tokens', pair(total(made?.input_tokens), 'in', total(made?.output_tokens), 'out')],
      ['Lines', pair(lines('+', made?.agent_lines_added), '', lines('-', made?.agent_lines_removed), '')],
    ].filter(([, value]) => value),
  );
  const kinds = $derived([justYou, session.withAgent, session.alone].filter(Boolean).length);
  const long = (ms: number) => exact(Math.round(ms / 1000) * 1000);
</script>

<section class="card visit-open" aria-label="{project}, {clockTime.format(session.start)}">
  <header>
    <div>
      <h3><a href="/projects/{session.project}">{project}</a></h3>
      <p class="rule">{clockTime.format(session.start)} to {clockTime.format(session.end)}</p>
    </div>
    <button type="button" class="shut" aria-label="Close" onclick={onclose}><svg width="16" height="16" viewBox="0 0 24 24" aria-hidden="true"><path d="M5 5l14 14M19 5 5 19" stroke="currentColor" stroke-width="2.6" stroke-linecap="round" /></svg></button>
  </header>

  <div class="halves" class:halves--one={!withAgents}>
    <div>
      <p class="sum"><strong>{duration(session.counted || session.alone)}</strong> {!session.counted ? 'agent alone, not counted' : kinds > 1 ? 'counted' : justYou ? 'counted, just you' : 'counted, all in tandem'}</p>
      <Meter zones={[{ kind: 'you', value: justYou }, { kind: 'with', value: session.withAgent }, { kind: 'alone', value: session.alone }]} of={whole} />
      {#if kinds > 1}<dl class="split-key">
        {#if justYou}<div><dt><i class="swatch"></i>Just you</dt><dd>{duration(justYou)}</dd></div>{/if}
        {#if session.withAgent}<div><dt><i class="swatch swatch--tandem"></i>In tandem</dt><dd>{duration(session.withAgent)}</dd></div>{/if}
        {#if session.alone}<div><dt><i class="swatch swatch--solo"></i>Agent alone</dt><dd>{duration(session.alone)}</dd></div>{/if}
      </dl>{/if}
    </div>
    {#if withAgents}
      <div>
        {#if during.data}
          <ul class="crew">
            {#each agents as agent (agent.id)}
              <li><span class="logo-tile" aria-hidden="true"><AgentMark material={agent.material} name={agent.name} /></span><span><b>{agent.name}</b><small>ran {duration(agent.ran)}</small></span></li>
            {/each}
          </ul>
          <dl class="facts">
            {#each facts as [label, value] (label)}<div><dt>{label}</dt><dd>{value}</dd></div>{/each}
          </dl>
          <p class="rule">Agent figures cover every project in this time.</p>
        {:else if during.error}
          <Problem error={during.error} retry={() => during.refetch()} />
        {:else}
          <Skeleton height="8rem" />
        {/if}
      </div>
    {/if}
  </div>

  {#if report}
    <details class="why">
      <summary>How this was counted</summary>
      <p class="reckon">
        {#if report.counted}{#if report.direct + report.inferred === report.counted}{long(report.direct)} seen directly{report.inferred ? `, ${long(report.inferred)} estimated` : ''}.{:else}The split between seen and estimated time isn’t available.{/if}{/if}
        {#if report.runtime}The agent ran {long(report.runtime)}: {long(report.shared)} alongside you and {long(report.runtime - report.shared)} alone, which isn’t counted.{/if}
      </p>
      <ul class="intervals">
        {#each report.rows as row (row.start)}
          <li class:is-out={!row.ms}>
            <span class="at">{clockTime.format(row.start)} to {clockTime.format(row.end)}</span>
            <span class="item" data-basis={row.basis} class:is-shared={row.agent && row.ms > 0}>{row.label}{row.basis === 'inferred' ? ', estimated' : ''}</span>
            <span class="length">{row.ms && row.ms !== row.end - row.start ? `${long(row.ms)} of ` : ''}{long(row.end - row.start)}</span>
          </li>
        {/each}
      </ul>
      {#if report.gaps}<p class="rule missing">Something missing? <a href="/settings?section=devices">Check your computers</a>.</p>{/if}
    </details>
  {:else}
    <p class="rule" role="status">This session changed. Refresh the page to see how it was counted.</p>
  {/if}
</section>

<style>
  .visit-open { container-type: inline-size; padding: 1.5rem 1.6rem 1rem; overflow-wrap: anywhere; }
  header { display: flex; align-items: start; justify-content: space-between; gap: 1rem; }
  h3 { font-size: 1.35rem; font-weight: 700; line-height: 1.2; letter-spacing: -.03em; }
  h3 a { text-decoration: none; }
  h3 a:hover { text-decoration: underline; text-decoration-thickness: 2px; }
  .shut { display: grid; flex: none; place-items: center; width: 40px; height: 40px; margin: -.5rem -.6rem 0 0; border-radius: 10px; color: var(--muted); }
  .shut:hover { background: var(--shell); color: var(--ink); }
  .halves { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 2rem clamp(2rem, 6cqi, 4rem); margin-block: 1.1rem 1rem; }
  .halves--one { grid-template-columns: minmax(0, 32rem); }
  .sum { margin-block-end: .9rem; color: var(--muted); }
  .sum strong { margin-inline-end: .25rem; color: var(--ink); font-size: 3rem; font-weight: 700; line-height: 1; letter-spacing: -.05em; white-space: nowrap; }
  .halves :global(.meter) { --h: 16px; }
  dt { color: var(--muted); }
  dd { font-weight: 600; font-variant-numeric: tabular-nums; }
  .split-key { display: flex; flex-wrap: wrap; gap: .8rem 1.8rem; margin-block-start: 1rem; }
  .split-key dt { display: flex; align-items: center; gap: .45rem; font-size: .875rem; }
  .split-key dd { font-size: 1.15rem; font-weight: 700; letter-spacing: -.02em; }
  .crew { display: flex; flex-wrap: wrap; gap: .8rem 1.6rem; }
  .crew li { display: flex; align-items: center; gap: .65rem; }
  .crew b { display: block; font-weight: 600; line-height: 1.25; }
  .crew small { color: var(--muted); font-size: .85rem; }
  .facts { display: grid; grid-template-columns: repeat(auto-fill, minmax(7.5rem, 1fr)); gap: .8rem 1rem; margin-block: 1.2rem .9rem; }
  .facts dt { font-size: .84rem; }
  .why { border-block-start: 1px solid var(--line); }
  .why > summary { min-height: 48px; }
  .reckon { max-width: 44rem; color: var(--muted); font-size: .9rem; }
  .intervals { margin-block: .6rem; }
  .intervals li + li { border-block-start: 1px solid var(--line); }
  .intervals .is-out { color: var(--muted); }
  .missing { padding-block-end: .6rem; }
  .intervals li { display: grid; grid-template-columns: 11.5rem minmax(0, 1fr) auto; align-items: center; gap: .75rem; min-height: 42px; }
  .at, .length { font-size: .875rem; font-variant-numeric: tabular-nums; }
  .at { color: var(--muted); font-weight: 400; }
  .length { font-weight: 600; }
  .item { display: flex; align-items: center; gap: .6rem; }
  .item::before { content: ''; flex: none; width: .7rem; height: .7rem; border-radius: 50%; background: var(--you); }
  .item.is-shared::before { border-radius: 50% 2px 2px 50%; background: var(--with); }
  .item[data-basis='inferred']:not(.is-shared)::before { background: var(--brand-pale); }
  .item[data-basis='agent']::before { border-radius: 2px; background: var(--alone); }
  .item:is([data-basis='gap'], [data-basis='unclassified'])::before { background: none; box-shadow: inset 0 0 0 1.5px var(--line-strong); }
  @container (max-width: 44rem) {
    .halves { grid-template-columns: minmax(0, 1fr); }
  }
  @container (max-width: 34rem) {
    .intervals li { grid-template-columns: minmax(0, 1fr) auto; gap: .1rem .6rem; padding-block: .6rem; }
    .at { grid-column: 1 / -1; }
  }
</style>
