<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { createMutation, createQuery, useQueryClient } from '@tanstack/svelte-query';
  import { api, unwrap, type Schemas } from '#lib/api/client.ts';
  import { when } from '#lib/format.ts';
  import Problem from '#lib/ui/Problem.svelte';
  import { toast } from '#lib/ui/toast.svelte.ts';

  let { hook, onremoved }: { hook: Schemas['Webhook']; onremoved: () => void } = $props();
  const client = useQueryClient();
  let open = $state(false);
  const key = $derived(['deliveries', hook.id]);
  const deliveries = createQuery(() => ({
    queryKey: key,
    queryFn: () => unwrap(api.GET('/api/v1/webhooks/{id}/deliveries', { params: { path: { id: hook.id } } })),
    enabled: open,
    refetchInterval: open ? 5000 : false,
  }));
  const remove = createMutation(() => ({
    mutationFn: () => unwrap(api.DELETE('/api/v1/webhooks/{id}', { params: { path: { id: hook.id } } })),
    onSuccess: onremoved,
  }));
  const ping = createMutation(() => ({
    mutationFn: () => unwrap(api.POST('/api/v1/webhooks/{id}/ping', { params: { path: { id: hook.id } } })),
    onSuccess: () => {
      toast('Ping queued');
      client.invalidateQueries({ queryKey: key });
    },
  }));
  const resend = createMutation(() => ({
    mutationFn: (delivery: string) =>
      unwrap(api.POST('/api/v1/webhooks/{id}/deliveries/{delivery}/resend', { params: { path: { id: hook.id, delivery } } })),
    onSuccess: () => client.invalidateQueries({ queryKey: key }),
  }));

  function progress(d: Schemas['Delivery']): [string, string] {
    if (d.delivered_at) return ['Delivered', 'is-good'];
    if (d.dead_at) return ['Gave up', 'is-bad'];
    return d.attempts ? ['Retrying', 'is-warn'] : ['Waiting', 'is-quiet'];
  }
</script>

<li class="!grid-cols-1">
  <div class="card-head">
    <span class="code">{hook.url}</span>
    <span class="actions">
      <button type="button" class="pill pill--small" aria-expanded={open} aria-controls="deliveries-{hook.id}" onclick={() => (open = !open)}>Deliveries</button>
      <button type="button" class="pill pill--small" disabled={ping.isPending} onclick={() => ping.mutate()}>Ping</button>
      <button type="button" class="pill pill--small pill--danger" disabled={remove.isPending} onclick={() => remove.mutate()}>Remove</button>
    </span>
  </div>
  <Problem error={remove.error ?? ping.error ?? resend.error ?? deliveries.error} />
  {#if open && deliveries.data}
    <ul class="rows" id="deliveries-{hook.id}" aria-label="Deliveries for {hook.url}">
      {#each deliveries.data as delivery (delivery.id)}
        <li>
          <span><b>{delivery.event_type}</b><small>{when(delivery.created_at)} · {delivery.attempts} {delivery.attempts === 1 ? 'try' : 'tries'}{delivery.last_status ? ` · HTTP ${delivery.last_status}` : ''}{delivery.last_error ? ` · ${delivery.last_error}` : ''}</small></span>
          <span class="actions">
            <span class="badge {progress(delivery)[1]}">{progress(delivery)[0]}</span>
            {#if delivery.delivered_at || delivery.dead_at}<button type="button" class="pill pill--small" disabled={resend.isPending} onclick={() => resend.mutate(delivery.id)}>Resend</button>{/if}
          </span>
        </li>
      {:else}
        <li><span>Nothing sent yet.</span></li>
      {/each}
    </ul>
  {/if}
</li>
