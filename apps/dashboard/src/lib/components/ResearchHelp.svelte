<!-- SPDX-License-Identifier: AGPL-3.0-only
     The assessment: what is sent, then one made-up example at a time. Nothing leaves before the member agrees. -->
<script lang="ts">
  import { createMutation, createQuery, useQueryClient } from '@tanstack/svelte-query';
  import { api, unwrap } from '#lib/api/client.ts';
  import { keys } from '#lib/queries.ts';
  import { ANSWERS, contribution, preferences, remaining, type Answer, type Scenario } from '#lib/research.ts';
  import Dialog from '#lib/ui/Dialog.svelte';
  import Problem from '#lib/ui/Problem.svelte';
  import Skeleton from '#lib/ui/Skeleton.svelte';

  let { open = $bindable(false) }: { open?: boolean } = $props();

  const client = useQueryClient();
  const chosenBefore = createQuery(() => ({ ...preferences(), enabled: open }));
  const scenarios = createQuery(() => ({
    queryKey: ['research-scenarios'],
    queryFn: () => unwrap(api.GET('/api/v1/research/scenarios')),
    enabled: open,
  }));
  const schema = createQuery(() => ({
    queryKey: ['research-schema'],
    queryFn: () => unwrap(api.GET('/api/v1/research/contribution-schema')),
    enabled: open,
  }));

  let skipped = $state(new Set<string>());
  let response = $state<Answer | ''>('');
  const left = $derived(remaining(scenarios.data ?? [], chosenBefore.data?.answered ?? [], skipped));
  const current = $derived(left[0]);

  const agree = createMutation(() => ({
    mutationFn: () => unwrap(api.PUT('/api/v1/me/research-preferences', { body: { participating: true, consent_version: schema.data?.consent_version } })),
    onSuccess: () => client.invalidateQueries({ queryKey: keys.research }),
  }));
  const decline = createMutation(() => ({
    mutationFn: () => unwrap(api.PUT('/api/v1/me/research-preferences', { body: { dismissed: true } })),
    onSuccess: () => {
      open = false;
      return client.invalidateQueries({ queryKey: keys.research });
    },
  }));
  const send = createMutation(() => ({
    mutationFn: (scenario: Scenario) => unwrap(api.POST('/api/v1/research/contributions', { body: contribution(scenario, response as Answer) })),
    onSuccess: async () => {
      response = '';
      await client.invalidateQueries({ queryKey: keys.research });
    },
  }));

  function skip(scenario: Scenario) {
    skipped = new Set([...skipped, scenario.id]);
    response = '';
  }
</script>

<Dialog bind:open title="Help Tandem understand how we build.">
  <Problem error={chosenBefore.error ?? scenarios.error ?? schema.error ?? agree.error ?? decline.error ?? send.error} />
  {#if !chosenBefore.data || !scenarios.data || !schema.data}
    <Skeleton height="8rem" />
  {:else if !chosenBefore.data.participating}
    <p>Tandem is learning to recognize meaningful development, including working with AI. You can help by assessing fictional development examples without sharing your code, prompts, files or development history.</p>
    <p>Participation is optional and will never change your tracked hours or rewards.</p>
    <details>
      <summary>What is sent, and what is kept</summary>
      <p>For each example you answer, these fields and no others:</p>
      <p class="code">{schema.data.fields.join(', ')}</p>
      <p>Your account is checked but not stored with the answer. Tandem remembers which examples you answered, not what you said. Answers are kept for {schema.data.kept_days} days. Because they carry no account, they can’t be picked out and removed later. When few people take part, whoever runs the server could still guess whose an answer was from its timing.</p>
    </details>
    <div class="actions">
      <button type="button" class="pill" disabled={decline.isPending} onclick={() => decline.mutate()}>No thanks</button>
      <button type="button" class="pill pill--primary" disabled={agree.isPending} onclick={() => agree.mutate()}>I agree, show an example</button>
    </div>
  {:else if current}
    <form class="stack-form" onsubmit={(event) => (event.preventDefault(), response && send.mutate(current))}>
      <p>A made-up situation, not yours. {left.length} left.</p>
      <h3>{current.title}</h3>
      <ol class="list-decimal space-y-1 pl-5">{#each current.steps as step, i (i)}<li>{step}</li>{/each}</ol>
      <fieldset class="choices">
        <legend>What would you count here?</legend>
        {#each ANSWERS as [value, label] (value)}
          <label><input type="radio" name="response" {value} bind:group={response} />{label}</label>
        {/each}
      </fieldset>
      <div class="actions">
        <button type="button" class="pill" onclick={() => (open = false)}>Stop for now</button>
        <button type="button" class="pill" onclick={() => skip(current)}>Skip</button>
        <button type="submit" class="pill pill--primary" disabled={!response || send.isPending}>Send answer</button>
      </div>
    </form>
  {:else}
    <p role="status">Thanks for helping improve Tandem. There are no more examples for now.</p>
    <div class="actions"><button type="button" class="pill" onclick={() => (open = false)}>Close</button></div>
  {/if}
</Dialog>

<style>
  .choices { display: grid; gap: 0.15rem; border: 0; padding: 0; }
  .choices legend { font-weight: 600; margin-block-end: 0.35rem; }
  .choices label { display: flex; align-items: center; gap: 0.6rem; min-height: 40px; }
  summary { cursor: pointer; min-height: 32px; font-weight: 600; }
</style>
