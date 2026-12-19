<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { createMutation, createQuery } from '@tanstack/svelte-query';
  import { api, unwrap } from '#lib/api/client.ts';
  import { when } from '#lib/format.ts';
  import Switch from '#lib/ui/Switch.svelte';
  import Problem from '#lib/ui/Problem.svelte';
  import Skeleton from '#lib/ui/Skeleton.svelte';

  const status = createQuery(() => ({
    queryKey: ['shared-learning'],
    queryFn: () => unwrap(api.GET('/api/v1/me/learning')),
    refetchInterval: 300_000,
  }));
  const choice = createMutation(() => ({
    mutationFn: (participating: boolean) => unwrap(api.PUT('/api/v1/me/learning', { body: { participating } })),
    onSuccess: () => status.refetch(),
  }));
  const model = $derived(status.data);
</script>

<Problem error={status.error ?? choice.error} />
{#if model}
  <section class="card panel" aria-labelledby="shared-title">
    <h2 id="shared-title">Shared model</h2>
    <p>When activity continues, will a person interact in the next ten minutes? Tandem learns from patterns across members who opt in. This experiment never changes hours or rankings.</p>
    {#if model.brier != null && model.baseline != null}
      <dl class="figures">
        <div><dt>Training windows</dt><dd>{model.training_windows?.toLocaleString()}</dd></div>
        <div><dt>Test windows from other members</dt><dd>{model.test_windows?.toLocaleString()}</dd></div>
        <div><dt>Model error</dt><dd>{model.brier.toFixed(4)}</dd></div>
        <div><dt>Constant prediction error</dt><dd>{model.baseline.toFixed(4)}</dd></div>
      </dl>
      <p class="rule">Update {model.generation} · {when(model.evaluated_at)}</p>
      <p>Lower Brier scores mean smaller prediction errors. The constant prediction uses the average rate of human activity in training.</p>
    {:else}
      <h3>Waiting for enough activity</h3>
      <p class="rule">Training runs during quiet periods. Training, validation and testing each need at least ten different members with consecutive windows.</p>
    {/if}
  </section>
  <section class="card panel" aria-labelledby="participation">
    <h2 id="participation">Your participation</h2>
    <p>The server uses counts and timing from new activity your recorder already syncs, including human interactions and agent tool calls. Only windows after you join and within the last seven days are used. Learned weights carry forward until a participant leaves. No transcript text, personal labels or local weights are uploaded.</p>
    <p>Members see aggregate scores. Turn this off to leave. If your windows were used, Tandem resets the shared model to its simulated starting point. Your recorded history stays intact.</p>
    <Switch label="Include my activity in shared learning" checked={model.participating} disabled={choice.isPending} onchange={(value) => choice.mutate(value)} />
  </section>
{:else if !status.error}
  <Skeleton height="10rem" />
{/if}
