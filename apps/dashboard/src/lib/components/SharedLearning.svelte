<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { createMutation, createQuery } from '@tanstack/svelte-query';
  import { api, unwrap } from '#lib/api/client.ts';
  import { when } from '#lib/format.ts';
  import Switch from '#lib/ui/Switch.svelte';
  import Problem from '#lib/ui/Problem.svelte';
  import Select from '#lib/ui/Select.svelte';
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
  <section class="set" aria-labelledby="participation">
    <div>
      <h2 id="participation">Shared learning</h2>
      <p>Helps Tandem get better at estimating time. Never changes your hours or ranking.</p>
    </div>
    <div>
      <Switch label="Include my activity in shared learning" checked={model.participating} disabled={choice.isPending} onchange={(value) => choice.mutate(value)} />
      <p>It uses counts and timing from new activity. Transcripts stay on your computer, and leaving deletes your time reviews.</p>
      <details class="fold">
        <summary>What’s used, and what leaving does</summary>
        <p>The server uses counts and timing from new activity your recorder already syncs, including human interactions and agent tool calls. Only windows after you join and within the last seven days are used. Transcripts, local training labels and personal model weights stay on your device. You choose which time reviews to send.</p>
        <p>Leaving deletes your time reviews and keeps your recorded history. If the forecast used your activity, scores disappear for everyone until the next evaluation. Tandem resets the network that used your activity for training or validation. Testing alone leaves the networks unchanged.</p>
        <p>{#if model.brier != null && model.baseline != null}Latest forecast error: {model.brier.toFixed(4)}, against {model.baseline.toFixed(4)} for always guessing the average. Tested on {model.test_windows?.toLocaleString()} windows from other members, {when(model.evaluated_at)}.{:else}{model.generation ? 'Waiting for fresh forecast scores.' : 'No forecast scores yet: waiting for enough activity.'}{/if}</p>
      </details>
    </div>
  </section>
  {#if model.participating}
  <section class="set" aria-labelledby="shared-title">
    <div>
      <h2 id="shared-title">Check an estimate</h2>
      <p>Tell it how long you really worked. This never edits your hours.</p>
    </div>
    <div>
      <p>How many minutes did you spend actively working, including reading or thinking? Leave out unattended agent runs.</p>
      <Problem error={reviews.error ?? submit.error} />
      {#if submit.isSuccess}<p role="status">Review saved.</p>{/if}
      {#if reviews.isFetching}
        <Skeleton height="4rem" />
      {:else if reviews.data?.starts?.length}
        <form class="stack-form" onsubmit={(e) => {
          e.preventDefault();
          if (start != null && minutes != null && reviews.data) submit.mutate({start_ms: start, minutes, release: reviews.data.release});
        }}>
          <div class="field"><span>Recent activity</span>
            <Select label="Recent activity" placeholder="Choose a ten-minute window" bind:value={start} onchange={() => { minutes = undefined; submit.reset(); }}
              options={reviews.data.starts.map((at) => ({ value: at, label: `${new Date(at).toLocaleDateString()}, ${clock(at)} to ${clock(at + 600000)}` }))} />
          </div>
          <label class="field">Minutes you worked
            <input class="input" type="number" required min="0" max="10" step="1" placeholder="0 to 10" bind:value={minutes} />
          </label>
          <p class="rule">Only answer for times you remember. Your answer is linked to your account for up to 30 days, with the window and the estimate.</p>
          <button class="pill pill--primary" disabled={submit.isPending || start == null || minutes == null}>Send time review</button>
        </form>
      {:else if !reviews.error}
        <p class="rule">No windows to review yet. They appear after the time model processes new activity from the last day.</p>
      {/if}
    </div>
  </section>
  {/if}
{:else if !status.error}
  <Skeleton height="10rem" />
{/if}
