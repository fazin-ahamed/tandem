<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { goto } from '$app/navigation';
  import { page } from '$app/state';
  import { createMutation, createQuery, useQueryClient } from '@tanstack/svelte-query';
  import { api, unwrap } from '#lib/api/client.ts';
  import Onboard from '#lib/components/Onboard.svelte';
  import { hackClubError } from '#lib/hackclub.ts';
  import { installFirst, route, signUpFirst } from '#lib/onboard.ts';
  import { methods as methodsQuery, safeNext } from '#lib/queries.ts';
  import Problem from '#lib/ui/Problem.svelte';
  import Icon from '#lib/ui/icons/Icon.svelte';
  import Skeleton from '#lib/ui/Skeleton.svelte';

  let code = $state('');
  const client = useQueryClient();
  const methods = createQuery(methodsQuery);
  const next = $derived(safeNext(page.url.searchParams.get('next')));
  const failure = $derived(hackClubError(page.url.searchParams.get('error')));
  // Someone on the way to adding a computer is likely new, so the page says what comes before and after.
  const pairing = $derived(next.startsWith('/pair'));
  const joining = $derived(pairing || next === '/setup');
  const steps = $derived(!joining ? [] : pairing ? route(installFirst, 1) : route(signUpFirst, 0));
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

{#snippet details()}
  <div class="saddlebag">
    <section aria-labelledby="shares-title">
      <h2 id="shares-title">What comes over from Hack Club</h2>
      <ul class="bag">
        <li>Your Slack name<small>Your link handle comes from it, and you can change that in Settings.</small></li>
        <li>Account ID<small>So you can sign back in.</small></li>
        <li>Verification status</li>
      </ul>
    </section>
    <section aria-labelledby="never-title">
      <h2 id="never-title">Never asked for</h2>
      <ul class="bag bag--kept">
        {#each ['Email', 'Address', 'Birthday'] as item (item)}<li><span class="bag-lock" aria-hidden="true"><Icon name="shield-check" size={18} /></span>{item}</li>{/each}
      </ul>
    </section>
  </div>
{/snippet}

<Onboard {steps} art="crank" children={methods.data?.hackclub ? details : undefined}>
  {#snippet head()}
    <div class="onboard-head">
      <h1>{joining ? 'Sign up for Tandem' : 'Sign in to Tandem'}</h1>
      <p>{joining ? 'Free, with your Hack Club account. Already have one here? The same button signs you in.' : 'New here? The same button creates your account.'}</p>
    </div>
    <Problem error={failure} />
    {#if methods.data?.hackclub}
      <a class="hc-button" href="/api/v1/auth/hackclub/start?next={encodeURIComponent(next)}" data-sveltekit-reload>
        <!-- Hack Club's mark, from Simple Icons (CC0). -->
        <svg viewBox="0 0 24 24" aria-hidden="true"><circle cx="12" cy="12" r="9" fill="#fff" /><path fill="#ec3750" d="M12 0C2.4 0 0 2.4 0 12s2.4 12 12 12 12-2.4 12-12S21.6 0 12 0zm4.5 19.5094h-3.3094V13.003c0-.975-.1875-1.6218-.8343-1.6218-.7125 0-1.575 1.003-1.575 2.625v5.503H7.5V4.9689l3.2906-.5625v5.428c.7125-.6468 1.7063-.928 2.7188-.928 2.1562 0 2.9906 1.4156 2.9906 3.628z" /></svg>
        {joining ? 'Continue with Hack Club' : 'Sign in with Hack Club'}
      </a>
    {:else if methods.isPending && !asksCode}
      <Skeleton height="3.5rem" />
    {/if}
    {#if asksCode}
      <form
        class="card panel stack-form on-ivory"
        onsubmit={(event) => {
          event.preventDefault();
          signIn.mutate();
        }}
      >
        <p>Paste your one-time sign-in code. Each code works once and lasts 15 minutes.</p>
        <label class="field">Sign-in code
          <input class="input code" bind:value={code} required type="password" autocomplete="one-time-code" spellcheck="false" />
        </label>
        <Problem error={signIn.error} />
        <button class="pill pill--primary" type="submit" disabled={signIn.isPending || !code.trim()}>
          {#if signIn.isPending}<span class="spinner" aria-hidden="true"></span>{/if}Sign in
        </button>
      </form>
    {/if}
    <p class="onboard-foot">Tandem is free and in beta, so expect rough edges. <a href="https://github.com/fazin-ahamed/tandem/blob/main/PRIVACY.md" rel="noreferrer">How your data is handled</a></p>
  {/snippet}
</Onboard>
