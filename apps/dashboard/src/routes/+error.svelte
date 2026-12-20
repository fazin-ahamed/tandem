<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { page } from '$app/state';
</script>

<main class="center" id="main" tabindex="-1">
  <h1>{page.status === 404 ? 'Nothing here' : 'Something broke'}</h1>
  <p class="text-muted">{page.status === 404 ? 'The address may be mistyped.' : page.error?.message}</p>
  <p><a class="pill pill--primary" href="/dashboard">Go to my week</a></p>
</main>
