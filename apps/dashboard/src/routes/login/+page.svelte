<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { goto } from '$app/navigation';
  import { page } from '$app/state';
  import { createMutation, useQueryClient } from '@tanstack/svelte-query';
  import { api, unwrap } from '#lib/api/client.ts';
  import { safeNext } from '#lib/queries.ts';
  import Problem from '#lib/ui/Problem.svelte';

  let code = $state('');
  const client = useQueryClient();
  const signIn = createMutation(() => ({
    mutationFn: () => unwrap(api.POST('/api/v1/auth/login', { body: { code: code.trim() } })),
    onSuccess: async () => {
      client.clear();
      await goto(safeNext(page.url.searchParams.get('next')), { replaceState: true });
    },
  }));
</script>

<svelte:head><title>Sign in · Tandem</title></svelte:head>

<main class="center" id="main">
  <h1>Sign in</h1>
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
  <p class="text-muted">No code? Ask whoever runs this Tandem for one.</p>
</main>
