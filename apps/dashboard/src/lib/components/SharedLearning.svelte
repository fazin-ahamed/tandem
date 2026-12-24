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
  let start = $state<number>();
  let minutes = $state<number>();
  const reviews = createQuery(() => ({
    queryKey: ['time-review'],
    queryFn: () => unwrap(api.GET('/api/v1/me/time-feedback')),
    enabled: !!model?.participating,
    refetchOnWindowFocus: false,
    gcTime: 0,
  }));
  const submit = createMutation(() => ({
    mutationFn: (body: { start_ms: number; minutes: number; release: string }) =>
      unwrap(api.PUT('/api/v1/me/time-feedback', { body })),
    onSuccess: () => {
      start = minutes = undefined;
      return reviews.refetch();
    },
  }));
  const clock = (at: number) => new Date(at).toLocaleTimeString([], { hour: 'numeric', minute: '2-digit' });
</script>

<Problem error={status.error ?? choice.error} />
{#if model}
  <section class="card panel on-ivory" aria-labelledby="shared-title">
    <h2 id="shared-title">Improve time estimates</h2>
    <p>How many minutes did you spend actively working, including reading or thinking? Leave out unattended agent runs. Your answer helps calibrate the time model across members. It never edits your hours or ranking.</p>
    {#if model.participating}
      <Problem error={reviews.error ?? submit.error} />
      {#if submit.isSuccess}<p role="status">Review saved.</p>{/if}
      {#if reviews.isFetching}
        <Skeleton height="4rem" />
      {:else if reviews.data?.starts?.length}
        <form class="stack-form" onsubmit={(e) => {
          e.preventDefault();
          if (start != null && minutes != null && reviews.data) submit.mutate({start_ms: start, minutes, release: reviews.data.release});
        }}>
          <label class="field">Recent activity
            <select class="input" required bind:value={start} onchange={() => { minutes = undefined; submit.reset(); }}>
              <option value={undefined} disabled>Choose a ten-minute window</option>
              {#each reviews.data.starts as at (at)}
                <option value={at}>{new Date(at).toLocaleDateString()} · {clock(at)} – {clock(at + 600000)}</option>
              {/each}
            </select>
          </label>
          <label class="field">Minutes you worked
            <input class="input" type="number" required min="0" max="10" step="1" placeholder="0–10" bind:value={minutes} />
          </label>
          <p class="rule">Only review windows you remember. Tandem links your answer, window and model estimate to your account for up to 30 days. Leaving deletes your reviews.</p>
          <button class="pill pill--primary" disabled={submit.isPending || start == null || minutes == null}>Send time review</button>
        </form>
      {:else if !reviews.error}
        <p class="rule">No windows to review yet. They appear after the time model processes new activity from the last day.</p>
      {/if}
    {:else}
      <p class="rule">Join shared learning below to review your own ten-minute windows.</p>
    {/if}
  </section>
  <section class="card panel" aria-labelledby="forecast">
    <h2 id="forecast">Activity forecast</h2>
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
      <h3>{model.generation ? 'Waiting for fresh scores' : 'Waiting for enough activity'}</h3>
      <p class="rule">Training runs during quiet periods. Training, validation and testing each need at least ten different members with consecutive windows.</p>
    {/if}
  </section>
  <section class="card panel" aria-labelledby="participation">
    <h2 id="participation">Your participation</h2>
    <p>The server uses counts and timing from new activity your recorder already syncs, including human interactions and agent tool calls. Only windows after you join and within the last seven days are used. Transcripts, local training labels and personal model weights stay on your device. You choose which time reviews to send.</p>
    <p>Leaving deletes your time reviews and keeps your recorded history. If the forecast used your activity, scores disappear for everyone until the next evaluation. Tandem resets the network that used your activity for training or validation. Testing alone leaves the networks unchanged.</p>
    <Switch label="Include my activity in shared learning" checked={model.participating} disabled={choice.isPending} onchange={(value) => choice.mutate(value)} />
  </section>
{:else if !status.error}
  <Skeleton height="10rem" />
{/if}
