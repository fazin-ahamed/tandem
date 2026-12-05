<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { goto } from '$app/navigation';
  import { page } from '$app/state';
  import { createMutation, createQuery, useQueryClient } from '@tanstack/svelte-query';
  import { api, unwrap } from '#lib/api/client.ts';
  import { hackClubError } from '#lib/hackclub.ts';
  import { methods as methodsQuery, safeNext } from '#lib/queries.ts';
  import Problem from '#lib/ui/Problem.svelte';
  import Skeleton from '#lib/ui/Skeleton.svelte';

  let code = $state('');
  const client = useQueryClient();
  const methods = createQuery(methodsQuery);
  const next = $derived(safeNext(page.url.searchParams.get('next')));
  const failure = $derived(hackClubError(page.url.searchParams.get('error')));
  // Someone on the way to adding a computer is likely new, so the page says what comes before and after.
  const pairing = $derived(next.startsWith('/pair'));
  const joining = $derived(pairing || next === '/setup');
  const path = $derived(pairing ? ['Install', 'Sign up', 'Approve'] : ['Sign up', 'Install', 'Approve']);
  // A server with Hack Club sign-in doesn't ask for a code. The form stays reachable at `?with=code`, for an operator's
  // recovery code, and is the only way in on a server without Hack Club.
  const asksCode = $derived(
    page.url.searchParams.get('with') === 'code' || methods.data?.hackclub === false || methods.isError,
  );
  const signIn = createMutation(() => ({
    mutationFn: () => unwrap(api.POST('/api/v1/auth/login', { body: { code: code.trim() } })),
    onSuccess: async () => {
      client.clear();
      await goto(next, { replaceState: true });
    },
  }));
</script>

<svelte:head><title>{joining ? 'Sign up' : 'Sign in'} · Tandem</title></svelte:head>

<main class="center" id="main" tabindex="-1">
  <h1>{joining ? 'Sign up for Tandem' : 'Sign in'}</h1>
  {#if joining}
    <ol class="path" aria-label="Getting started">
      {#each path as step (step)}<li aria-current={step === 'Sign up' ? 'step' : undefined}>{step}</li>{/each}
    </ol>
  {/if}
  <p class="text-muted">Tandem is free. It’s in beta, so expect rough edges.</p>
  <Problem error={failure} />
  {#if methods.data?.hackclub}
    <a class="pill pill--primary" href="/api/v1/auth/hackclub/start?next={encodeURIComponent(next)}" data-sveltekit-reload>{joining ? 'Continue with Hack Club' : 'Sign in with Hack Club'}</a>
    <p class="text-muted">{joining ? 'Already have an account? The same button signs you in.' : 'New here? Your first sign-in creates your account.'}</p>
  {:else if methods.isPending && !asksCode}
    <Skeleton height="3rem" />
  {/if}
  {#if asksCode}
    <p class="text-muted">Paste your one-time sign-in code. Each code works once and lasts 15 minutes.</p>
    <form
      class="card panel stack-form"
      onsubmit={(event) => {
        event.preventDefault();
        signIn.mutate();
      }}
    >
      <label class="field">Sign-in code
        <input class="input code" bind:value={code} required type="password" autocomplete="one-time-code" spellcheck="false" />
      </label>
      <Problem error={signIn.error} />
      <button class="pill pill--primary" type="submit" disabled={signIn.isPending || !code.trim()}>
        {#if signIn.isPending}<span class="spinner" aria-hidden="true"></span>{/if}Sign in
      </button>
    </form>
  {/if}
</main>
