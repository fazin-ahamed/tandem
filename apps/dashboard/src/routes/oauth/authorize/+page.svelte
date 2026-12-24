<!-- SPDX-License-Identifier: AGPL-3.0-only
     Approving an app. The server checks the request and builds the redirect; nothing goes to an unregistered URL. -->
<script lang="ts">
  import { page } from '$app/state';
  import { createMutation, createQuery } from '@tanstack/svelte-query';
  import { api, ApiError, unwrap } from '#lib/api/client.ts';
  import { projects as projectsQuery } from '#lib/queries.ts';
  import Onboard from '#lib/components/Onboard.svelte';
  import Problem from '#lib/ui/Problem.svelte';
  import Segmented from '#lib/ui/Segmented.svelte';
  import Skeleton from '#lib/ui/Skeleton.svelte';

  const param = (name: string) => page.url.searchParams.get(name) ?? '';
  const request = $derived({
    client_id: param('client_id'),
    redirect_uri: param('redirect_uri'),
    scope: param('scope'),
    state: param('state'),
    code_challenge: param('code_challenge'),
    code_challenge_method: param('code_challenge_method'),
  });

  const consent = createQuery(() => ({
    queryKey: ['consent', request],
    queryFn: () => unwrap(api.GET('/api/v1/oauth/authorize', { params: { query: request } })),
    retry: false,
  }));
  const projects = createQuery(projectsQuery);
  let which = $state<'all' | 'some'>('all');
  let chosen = $state<string[]>([]);

  const decide = createMutation(() => ({
    mutationFn: (approve: boolean) =>
      unwrap(
        api.POST('/api/v1/oauth/authorize', {
          body: { ...request, approve, ...(approve && which === 'some' ? { project_ids: chosen } : {}) },
        }),
      ),
    onSuccess: (result) => {
      const { redirect } = result as { redirect: string };
      location.assign(redirect);
    },
  }));
  const signedOut = $derived(consent.error instanceof ApiError && consent.error.status === 401);
</script>

<svelte:head><title>Allow access · Tandem</title></svelte:head>

{#snippet details()}
  <div class="stack-form">
    <h2>It will be able to</h2>
    <ul class="bag">
      {#each consent.data?.scopes ?? [] as scope (scope.scope)}
        <li>{scope.description}</li>
      {/each}
    </ul>
    <Segmented bind:value={which} label="Which projects" options={[{ value: 'all', label: 'All projects' }, { value: 'some', label: 'Only some' }]} />
    {#if which === 'some'}
      <fieldset class="stack-form">
        <legend class="sr-only">Projects to share</legend>
        {#each projects.data ?? [] as project (project.id)}
          <label class="flex items-center gap-2"><input type="checkbox" value={project.id} bind:group={chosen} />{project.name}</label>
        {:else}
          <p class="text-muted">You have no projects yet.</p>
        {/each}
      </fieldset>
    {:else}
      <p class="text-muted">Includes projects you add later.</p>
    {/if}
    <Problem error={decide.error} />
    <div class="plates">
      <button type="button" class="plate" disabled={decide.isPending || (which === 'some' && !chosen.length)} onclick={() => decide.mutate(true)}>Allow</button>
      <button type="button" class="plate plate--hollow" disabled={decide.isPending} onclick={() => decide.mutate(false)}>Deny</button>
    </div>
    <p class="text-muted">You can revoke this any time in Settings. Tandem shares hours, not submissions or approvals.</p>
  </div>
{/snippet}

<Onboard art="crank" children={consent.data ? details : undefined}>
  {#snippet head()}
    <div class="onboard-head">
      {#if consent.data}
        <h1>Allow {consent.data.app_name}?</h1>
        <p>You’ll go back to <strong>{consent.data.redirect_host}</strong>.</p>
      {:else if signedOut}
        <h1>Sign in first</h1>
        <p><a class="pill pill--primary" href="/login?next={encodeURIComponent(page.url.pathname + page.url.search)}">Sign in to continue</a></p>
      {:else if consent.error}
        <h1>This request can’t be used</h1>
        <Problem error={consent.error} />
        <p>Go back to the app and try connecting again.</p>
      {:else}
        <Skeleton height="2.5rem" width="16rem" />
        <Skeleton height="6rem" index={1} />
      {/if}
    </div>
  {/snippet}
</Onboard>
