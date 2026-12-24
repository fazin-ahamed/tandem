<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { page } from '$app/state';
  import TandemBike from '#lib/components/TandemBike.svelte';
</script>

<main class="center" id="main" tabindex="-1">
  <TandemBike riders="none" />
  <h1>{page.status === 404 ? 'Wrong turn' : 'The chain came off'}</h1>
  <p class="text-muted">{page.status === 404 ? 'There’s no page at this address.' : page.error?.message}</p>
  <p><a class="pill pill--primary" href="/dashboard">Go to my week</a></p>
</main>
