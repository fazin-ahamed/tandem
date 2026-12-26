<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<!-- What `tandem doctor` says, laid out. -->
<script lang="ts">
  import Kubai from './Kubai.svelte';
  import { recorder } from './recorder.svelte.ts';
  import { parseReport } from './widget.ts';
  const report = $derived(parseReport(recorder.report));
  // Connected tools first.
  const tools = $derived([...report.tools].sort((a, b) => Number(b.connected) - Number(a.connected)));
</script>

<header class="page-head">
  <div>
    <h1>Connections</h1>
    <p>What reports to Tandem on this computer.</p>
  </div>
  <button class="btn" disabled={recorder.checking} onclick={recorder.check}><Kubai name="sync" size={14} />{recorder.checking ? 'Checking…' : 'Check again'}</button>
</header>

{#if recorder.checking && !recorder.report}
  <p class="card empty" role="status">Checking connections…</p>
{:else}
  <div class="report" aria-live="polite">
    {#if tools.length}
      <section class="card">
        <h2>Tools</h2>
        <ul class="tool-list">
          {#each tools as tool (tool.name)}
            <li class:off={!tool.connected}>
              <i class="dot"></i>
              <strong>{tool.name}</strong>
              <span>{tool.connected ? tool.detail : 'Not connected'}</span>
            </li>
          {/each}
        </ul>
      </section>
    {/if}
    {#if report.facts.length}
      <section class="card">
        <h2>Recorder</h2>
        <dl class="facts">
          {#each report.facts as fact (fact.key)}
            <div><dt>{fact.key}</dt><dd>{fact.value}</dd></div>
          {/each}
        </dl>
      </section>
    {/if}
    {#if !tools.length && !report.facts.length}
      <pre class="card">{recorder.report.trim()}</pre>
    {:else if report.notes.length}
      <details class="card">
        <summary>More from the check<Kubai name="chevron-down" size={15} /></summary>
        <pre>{report.notes.join('\n')}</pre>
      </details>
    {/if}
  </div>
{/if}
