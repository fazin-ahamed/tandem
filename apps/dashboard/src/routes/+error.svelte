<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { page } from '$app/state';
  import PairArt from '#lib/components/PairArt.svelte';
</script>

<main class="view" id="main" tabindex="-1">
  <section class="card welcome">
    <div>
      <h1>{page.status === 404 ? 'Wrong turn' : 'Something broke'}</h1>
      <p>{page.status === 404 ? 'There’s no page at this address.' : page.error?.message}</p>
      <p><a class="pill pill--primary" href="/dashboard">Go to my week</a></p>
    </div>
    <PairArt asleep />
  </section>
</main>
