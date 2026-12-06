<!-- SPDX-License-Identifier: AGPL-3.0-only
     Approving a computer that signed in from its terminal. Nothing is sent until a button is pressed, and the code only
     goes back to that computer's loopback address. -->
<script lang="ts">
  import { page } from '$app/state';
  import { createMutation, createQuery } from '@tanstack/svelte-query';
  import { api, unwrap } from '#lib/api/client.ts';
  import Onboard from '#lib/components/Onboard.svelte';
  import { installFirst, route } from '#lib/onboard.ts';
  import { approvedUrl, defaultDeviceName, deniedUrl, parsePairing } from '#lib/pair.ts';
  import { me as meQuery } from '#lib/queries.ts';
  import Problem from '#lib/ui/Problem.svelte';
  import Skeleton from '#lib/ui/Skeleton.svelte';

  // A signed-out visitor is sent to sign in by the layout, then brought back here.
  const who = createQuery(meQuery);
  const pairing = $derived(parsePairing(page.url.searchParams));
  let typed = $state<string | null>(null);
  const label = $derived(typed ?? (pairing ? defaultDeviceName(pairing.platform) : ''));

  const approve = createMutation(() => ({
    mutationFn: async () => {
      if (!pairing) throw new Error('This link is incomplete.');
      return unwrap(api.POST('/api/v1/devices/browser-codes', { body: { label: label.trim(), challenge: pairing.challenge } }));
    },
    onSuccess: (answer) => {
      if (pairing) location.assign(approvedUrl(pairing, answer.code));
    },
  }));

  function deny() {
    if (pairing) location.assign(deniedUrl(pairing));
  }
</script>

<svelte:head><title>Pair this computer · Tandem</title></svelte:head>

<Onboard steps={pairing ? route(installFirst, 2) : []}>
  {#if !pairing}
    <div class="onboard-head">
      <h1>This link can’t be used</h1>
      <p>Run <span class="code">tandem login</span> on the computer again, and open the address it shows.</p>
    </div>
  {:else if who.data}
    <div class="onboard-head">
      <h1>Pair this computer?</h1>
      <p>A program on a computer is asking to connect to your account, <strong>{who.data.handle}</strong>.</p>
    </div>
    <label class="field">Device name
      <input class="input" value={label} oninput={(event) => (typed = event.currentTarget.value)} required maxlength="80" />
      <small>Shown in Settings. Use a name that tells you which computer it is.</small>
    </label>
    <section class="shares" aria-labelledby="can-title">
      <h2 id="can-title">It will be able to</h2>
      <ul>
        <li><span class="shares-mark" aria-hidden="true">✓</span><span><strong>Send your activity</strong></span></li>
        <li><span class="shares-mark" aria-hidden="true">✓</span><span><strong>Create and list your projects</strong>Including their repository links.</span></li>
      </ul>
    </section>
    <Problem error={approve.error} />
    <div class="decide">
      <p>Only approve if you just started this on this computer.</p>
      <button type="button" class="pill" disabled={approve.isPending} onclick={deny}>Deny</button>
      <button type="button" class="pill pill--primary" disabled={approve.isPending || !label.trim()} onclick={() => approve.mutate()}>Approve</button>
    </div>
    <p class="onboard-foot">If nothing happens after you approve, the sign-in on that computer has timed out. Run <span class="code">tandem login</span> there again.</p>
  {:else}
    <Skeleton height="2.5rem" width="16rem" />
    <Skeleton height="14rem" index={1} />
  {/if}
</Onboard>
