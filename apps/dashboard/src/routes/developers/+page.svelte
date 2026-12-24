<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { createMutation, createQuery, useQueryClient } from '@tanstack/svelte-query';
  import { api, unwrap, type Schemas } from '#lib/api/client.ts';
  import AppWebhooks from '#lib/components/AppWebhooks.svelte';
  import { keys } from '#lib/queries.ts';
  import Copy from '#lib/ui/Copy.svelte';
  import Dialog from '#lib/ui/Dialog.svelte';
  import Problem from '#lib/ui/Problem.svelte';
  import Skeleton from '#lib/ui/Skeleton.svelte';

  const client = useQueryClient();
  const apps = createQuery(() => ({ queryKey: keys.apps, queryFn: () => unwrap(api.GET('/api/v1/apps')) }));

  let creating = $state(false);
  let name = $state('');
  let redirects = $state('');
  let confidential = $state(true);
  let created = $state<Schemas['App'] | null>(null);
  const create = createMutation(() => ({
    mutationFn: () =>
      unwrap(
        api.POST('/api/v1/apps', {
          body: { name, confidential, redirect_uris: redirects.split(/\s+/).filter(Boolean) },
        }),
      ),
    onSuccess: (app) => {
      created = app;
      creating = false;
      name = redirects = '';
      client.invalidateQueries({ queryKey: keys.apps });
    },
  }));

  let removing = $state<Schemas['App'] | null>(null);
  const remove = createMutation(() => ({
    mutationFn: (id: string) => unwrap(api.DELETE('/api/v1/apps/{id}', { params: { path: { id } } })),
    onSuccess: () => {
      removing = null;
      client.invalidateQueries({ queryKey: keys.apps });
    },
  }));
</script>

<svelte:head><title>Developers · Tandem</title></svelte:head>

<main class="page" id="main" tabindex="-1">
  <div class="title-row">
    <h1>Developers</h1>
    <button type="button" class="pill pill--primary" onclick={() => (create.reset(), (creating = true))}>New app</button>
  </div>

  <section class="card panel on-green">
    <p>Read members’ hours with OAuth 2.0 (authorization code with PKCE). Your program keeps its own review and rewards; Tandem only answers how much time a project took. The <a href="/docs">API reference</a> walks every route and its types, and the <a href="/api/v1/openapi.json">OpenAPI document</a> is the machine-readable form of the same thing.</p>
    <Copy label="authorization address" text={`${location.origin}/oauth/authorize?client_id=…&redirect_uri=…&scope=time:read projects:read&state=…&code_challenge=…&code_challenge_method=S256`} />
  </section>

  {#if created}
    <section class="card panel" aria-live="polite">
      <h2>{created.name} is ready</h2>
      <Copy label="client ID" text={created.client_id} />
      {#if created.client_secret}
        <Copy label="client secret" text={created.client_secret} />
        <p class="notice">The secret is shown once. Keep it on your server.</p>
      {/if}
    </section>
  {/if}

  <Problem error={apps.error} retry={() => apps.refetch()} />
  {#if apps.data}
    {#each apps.data as app (app.client_id)}
      <section class="card panel">
        <div class="card-head">
          <h2>{app.name}</h2>
          <div class="actions">
            <span class="badge is-quiet">{app.confidential ? 'Server app' : 'Public app'}</span>
            <button type="button" class="pill pill--small pill--danger" onclick={() => (remove.reset(), (removing = app))}>Delete</button>
          </div>
        </div>
        <p>Client ID <span class="code">{app.client_id}</span></p>
        <p>Redirects: {#each app.redirect_uris as uri, i (uri)}<span class="code">{uri}</span>{i < app.redirect_uris.length - 1 ? ', ' : ''}{/each}</p>
        <AppWebhooks app={app.client_id} />
      </section>
    {:else}
      <section class="card panel"><p>No apps yet.</p></section>
    {/each}
  {:else if !apps.error}
    <Skeleton height="8rem" />
  {/if}
</main>

<Dialog bind:open={creating} title="New app">
  <form
    class="stack-form"
    onsubmit={(event) => {
      event.preventDefault();
      create.mutate();
    }}
  >
    <label class="field">Name <small>Members see it when they approve</small><input class="input" bind:value={name} required maxlength="80" /></label>
    <label class="field">Redirect URLs <small>One per line, https, or http://127.0.0.1 for native apps</small><textarea class="input code" bind:value={redirects} required></textarea></label>
    <label class="flex items-start gap-2"><input type="checkbox" bind:checked={confidential} class="mt-1" /><span><strong>Server app</strong><small class="block text-muted">Gets a client secret. Turn off for browser or desktop apps.</small></span></label>
    <Problem error={create.error} />
    <div class="actions">
      <button type="button" class="pill" onclick={() => (creating = false)}>Cancel</button>
      <button type="submit" class="pill pill--primary" disabled={create.isPending}>Create app</button>
    </div>
  </form>
</Dialog>

<Dialog bind:open={() => removing !== null, (open) => !open && (removing = null)} title="Delete {removing?.name}?" description="Every member’s access through this app ends, and its saved figures are deleted.">
  <Problem error={remove.error} />
  <div class="actions">
    <button type="button" class="pill" onclick={() => (removing = null)}>Keep it</button>
    <button type="button" class="pill pill--danger" disabled={remove.isPending} onclick={() => removing && remove.mutate(removing.client_id)}>Delete app</button>
  </div>
</Dialog>
