<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<!-- What is happening right now: the sitting under way, the pause, or nothing yet. -->
<script lang="ts">
  import { marks } from '../../../dashboard/src/lib/marks.ts';
  import Kubai from './Kubai.svelte';
  import { MARKS, agentName, clock, dur, markOf, recentAgentReport, span, type State } from './widget.ts';
  const icons = import.meta.glob<string>('../../../dashboard/static/marks/*.svg', { eager: true, query: '?url&no-inline', import: 'default' });
  let { st }: { st: State } = $props();
  const agent = $derived(st.current?.agent ?? null);
  const report = $derived(recentAgentReport(agent));
  const icon = $derived(agent ? icons['../../../dashboard/static/marks/' + marks[agentName(agent)] + '.svg'] : undefined);
  const mark = $derived(agent ? markOf(agent) : null);
</script>

{#if st.paused}
  <section class="card now is-paused" aria-label="Paused">
    <span class="now-icon"><Kubai name="pause" /></span>
    <div>
      <h2>Recording is paused</h2>
      <p>
        {#if st.paused.since_ms}Since {clock(st.paused.since_ms)}{#if st.paused.until_ms}, for {span(st.paused.until_ms - st.paused.since_ms)}{/if}.{/if}
        If you start working, Tandem asks first.
      </p>
    </div>
  </section>
{:else if st.current}
  <section class="card now" aria-label="Current session">
    <p class="label spread"><span>Current session</span><span class="num">since {clock(st.current.since_ms)}</span></p>
    <p class="now-row"><span class="project">{st.current.project ?? 'A project'}</span><span class="now-time num">{dur(st.current.counted_ms)}</span></p>
    {#if report}
      <p class="agent">
        {#if icon}<span class="tool-mark" style:mask-image={'url(' + icon + ')'} aria-hidden="true"></span>
        {:else if mark}<svg viewBox="0 0 24 24" width="13" height="13" aria-hidden="true"><path fill={MARKS[mark].color} d={MARKS[mark].path} /></svg>{/if}
        <span aria-hidden="true">{report.visible}</span>
        <span class="sr-only">{report.accessible}</span>
      </p>
    {/if}
  </section>
{:else}
  <section class="card now is-idle" aria-label="Current session">
    <p class="label">Current session</p>
    <p class="now-idle"><Kubai name="activity" />{st.paired ? 'No current session. Start working in a connected tool.' : 'Activity stays on this computer until you pair it.'}</p>
  </section>
{/if}
