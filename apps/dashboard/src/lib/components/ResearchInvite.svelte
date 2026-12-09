<!-- SPDX-License-Identifier: AGPL-3.0-only
     One dismissible card, shown only after Tandem has counted something and until the member answers either way. -->
<script lang="ts">
  import { createMutation, createQuery, useQueryClient } from '@tanstack/svelte-query';
  import { api, unwrap } from '#lib/api/client.ts';
  import { keys } from '#lib/queries.ts';
  import { preferences } from '#lib/research.ts';
  import Problem from '#lib/ui/Problem.svelte';
  import ResearchHelp from './ResearchHelp.svelte';

  const client = useQueryClient();
  const chosen = createQuery(() => ({ ...preferences(), staleTime: 300_000 }));
  let open = $state(false);
  const decline = createMutation(() => ({
    mutationFn: () => unwrap(api.PUT('/api/v1/me/research-preferences', { body: { dismissed: true } })),
    onSuccess: () => client.invalidateQueries({ queryKey: keys.research }),
  }));
</script>

{#if chosen.data?.invite}
  <section class="card panel" aria-labelledby="research-invite">
    <h2 id="research-invite">Help Tandem understand how we build.</h2>
    <p>Say what you’d count in a few made-up situations. It’s optional and shares none of your own work.</p>
    <div class="actions" style="justify-content: flex-start">
      <button type="button" class="pill" onclick={() => (open = true)}>See how I can help</button>
      <button type="button" class="pill" disabled={decline.isPending} onclick={() => decline.mutate()}>No thanks</button>
    </div>
    <Problem error={decline.error} />
  </section>
{/if}
<!-- Outside the condition: agreeing ends the invitation, and the examples must stay open. -->
{#if open}<ResearchHelp bind:open />{/if}
