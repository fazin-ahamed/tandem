<!-- SPDX-License-Identifier: AGPL-3.0-only
     Observed check activity: the recorder dashboard's card. A loop shows signals reported near a failing check.
     It adds no time. -->
<script lang="ts">
  import type { Schemas } from '#lib/api/client.ts';
  import { clockTime, duration, weekdayShort } from '#lib/format.ts';
  import { loopFacts, loopState, loopSummary, runStory } from '#lib/loops.ts';

  type Loop = Schemas['ProblemLoop'];
  let { loops, seconds, names }: { loops: Loop[]; seconds: number | null; names: Map<string, string> } = $props();

  // Newest first, as on the recorder's dashboard. A busy week has dozens, so the rest wait behind a button.
  const newest = $derived([...loops].reverse());
  const FIRST = 5;
  let all = $state(false);
  const shown = $derived(all ? newest : newest.slice(0, FIRST));
  const mark = { fail: '✕', pass: '✓', ran: '?' };
  const mine = (run: Loop['runs'][number], index: number) =>
    index > 0 && (run.edits > 0 || run.prompts > 0 || (run.agent && run.by === 'you'));
</script>

<section class="card problems" aria-labelledby="problems-title">
  <div class="card-head">
    <h2 id="problems-title">Observed check activity</h2>
    <p class="loop-key"><span class="pip is-ran is-mine"><span class="pip-mark" aria-hidden="true"></span></span> Ringed runs have human activity observed since the prior run</p>
  </div>
  <p class="problem-summary">{loopSummary(newest, seconds)}</p>
  {#if shown.length}
    <p class="rule">Time covers the project during these checks. A passing report can’t verify the exact build or who fixed it.</p>
  {/if}
  <ul class="loops">
    {#each shown as loop (loop)}
      {@const state = loopState(loop)}
      <li class="loop">
        <div class="loop-head">
          <strong>{loop.tool} · {names.get(loop.project_id) ?? 'Removed project'}</strong>
          <span class="badge is-{state.tone}">{state.text}</span>
        </div>
        <p class="loop-facts">{[`${weekdayShort.format(loop.start_ms)} ${clockTime.format(loop.start_ms)}`, ...loopFacts(loop, duration)].join(' · ')}</p>
        <ol class="trail" aria-label="Check runs in order">
          {#each loop.runs as run, index (index)}
            {@const story = `${clockTime.format(run.at_ms)} · ${runStory(run, index === 0)}`}
            <li class="pip is-{run.result}" class:is-mine={mine(run, index)} title={story}>
              <span class="sr-only">{story}</span><span class="pip-mark" aria-hidden="true">{mark[run.result]}</span>
            </li>
          {/each}
        </ol>
        <details class="loop-detail">
          <summary>Step by step<span class="sr-only"> for {loop.tool} in {names.get(loop.project_id) ?? 'a removed project'}</span></summary>
          <ol class="loop-steps">
            {#each loop.runs as run, index (index)}
              <li>{clockTime.format(run.at_ms)} · {runStory(run, index === 0)}</li>
            {/each}
          </ol>
        </details>
      </li>
    {/each}
  </ul>
  {#if newest.length > FIRST}
    <button type="button" class="pill pill--small loops-more" aria-expanded={all} onclick={() => (all = !all)}>
      {all ? 'Show fewer' : `Show all ${newest.length}`}
    </button>
  {/if}
</section>
