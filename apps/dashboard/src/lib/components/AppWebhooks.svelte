<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { createMutation, createQuery, useQueryClient } from '@tanstack/svelte-query';
  import { api, unwrap } from '#lib/api/client.ts';
  import Copy from '#lib/ui/Copy.svelte';
  import Problem from '#lib/ui/Problem.svelte';
  import { toast } from '#lib/ui/toast.svelte.ts';
  import WebhookRow from './WebhookRow.svelte';

  let { app }: { app: string } = $props();
  const client = useQueryClient();
  const key = $derived(['webhooks', app]);
  const hooks = createQuery(() => ({ queryKey: key, queryFn: () => unwrap(api.GET('/api/v1/apps/{id}/webhooks', { params: { path: { id: app } } })) }));

  let url = $state('');
  const add = createMutation(() => ({
    mutationFn: () => unwrap(api.POST('/api/v1/apps/{id}/webhooks', { params: { path: { id: app } }, body: { url: url.trim() } })),
    onSuccess: () => {
      url = '';
      client.invalidateQueries({ queryKey: key });
      toast('Webhook added. A test ping is on its way.');
    },
  }));
</script>

<div class="stack-form">
  <strong>Webhooks</strong>
  {#if hooks.data}
    <ul class="rows">
      {#each hooks.data as hook (hook.id)}
        <WebhookRow {hook} onremoved={() => client.invalidateQueries({ queryKey: key })} />
      {/each}
    </ul>
  {/if}
  <form
    class="inline-form"
    onsubmit={(event) => {
      event.preventDefault();
      add.mutate();
    }}
  >
    <label class="field">Receive changes at<input class="input" type="url" bind:value={url} required placeholder="https://example.com/tandem" /></label>
    <button type="submit" class="pill" disabled={add.isPending}>Add webhook</button>
  </form>
  <Problem error={add.error ?? hooks.error} />
  {#if add.data?.secret}
    <Copy label="signing secret" text={add.data.secret} />
    <p class="notice">Shown once. Verify <span class="code">Tandem-Signature: v1=HMAC-SHA256(secret, timestamp + "." + body)</span>.</p>
  {/if}
</div>
