<!-- SPDX-License-Identifier: AGPL-3.0-only
     What a maker tells the people who will look. The same form sends a project and sends it back after fixes. -->
<script lang="ts" module>
  export type Filled = { code_url: string; demo_url: string; about: string; features: string[]; whats_new: string };
</script>

<script lang="ts">
  import type { Schemas } from '#lib/api/client.ts';
  import Icon from './Icon.svelte';
  import Problem from '#lib/ui/Problem.svelte';

  let {
    start,
    earlier,
    fixing = false,
    label,
    busy,
    error,
    ready = true,
    oncode,
    onsend,
  }: {
    start: Filled;
    /** Where it was approved before, which makes this an update. */
    earlier?: Schemas['Earlier'] | null;
    fixing?: boolean;
    label: string;
    busy: boolean;
    error: Error | null;
    ready?: boolean;
    oncode?: (url: string) => void;
    onsend: (details: Schemas['ProjectDetails'], note: string) => void;
  } = $props();

  // svelte-ignore state_referenced_locally
  const first = $state.snapshot(start);
  let code = $state(first.code_url);
  let demo = $state(first.demo_url);
  let about = $state(first.about);
  let features = $state(first.features.length ? first.features : ['']);
  let news = $state(first.whats_new);
  let note = $state('');
  let own = $state(false);

  function submit(event: SubmitEvent) {
    event.preventDefault();
    onsend({ code_url: code, demo_url: demo, about, features: features.map((f) => f.trim()).filter(Boolean), whats_new: earlier ? news : '', own_work: own }, note);
  }
</script>

<form class="stack-form send-form" onsubmit={submit}>
  {#if fixing}
    <label class="field">What did you fix?<textarea class="input" bind:value={note} required minlength="3" maxlength="1000"></textarea></label>
  {/if}
  {#if earlier}
    <label class="field">What is new since {earlier.program}?<textarea class="input" bind:value={news} required minlength="10" maxlength="1000" placeholder="Something a person using it would notice"></textarea></label>
  {/if}
  <label class="field">What is it?<input class="input" bind:value={about} required minlength="3" maxlength="200" placeholder="One sentence is plenty" /></label>
  <div class="pairs">
    <label class="field">Code<input class="input" type="url" bind:value={code} onchange={() => oncode?.(code)} required maxlength="200" pattern="https://.*" placeholder="https://github.com/you/project" /></label>
    <label class="field">Demo<input class="input" type="url" bind:value={demo} required maxlength="200" pattern="https://.*" placeholder="https://" /></label>
  </div>
  <fieldset class="field">
    <legend>What should they try?</legend>
    {#each features as _, i (i)}
      <div class="try-line">
        <input class="input" aria-label="Thing to try {i + 1}" bind:value={features[i]} required={i === 0} minlength="3" maxlength="120" placeholder={i ? '' : 'Something it does, that works'} />
        {#if features.length > 1}<button type="button" class="pill" aria-label="Remove thing {i + 1}" onclick={() => features.splice(i, 1)}>Remove</button>{/if}
      </div>
    {/each}
    {#if features.length < 5}<button type="button" class="pill add" onclick={() => features.push('')}><Icon name="plus" size={16} />Add another</button>{/if}
  </fieldset>
  <label class="own"><input type="checkbox" bind:checked={own} required /><span>I made this. It isn’t school work, paid work or for another hackathon.</span></label>
  <Problem {error} />
  <div><button type="submit" class="pill pill--primary" disabled={busy || !ready}>{label}</button></div>
</form>

<style>
  .send-form { gap: 1.35rem; }
  .pairs { display: grid; grid-template-columns: repeat(auto-fit, minmax(min(100%, 16rem), 1fr)); gap: 1.35rem 1rem; }
  fieldset { margin: 0; padding: 0; border: 0; min-width: 0; }
  legend { margin-block-end: .4rem; padding: 0; }
  .try-line { display: grid; grid-template-columns: minmax(0, 1fr) auto; gap: .5rem; }
  .try-line > .input:only-child { grid-column: 1 / -1; }
  .add { justify-self: start; }
  .own { display: grid; grid-template-columns: auto minmax(0, 1fr); gap: .7rem; align-items: start; }
  .own input { margin-block-start: .15rem; }
</style>
