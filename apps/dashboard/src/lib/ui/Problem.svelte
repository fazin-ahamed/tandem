<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  let { error, retry }: { error: Error | null; retry?: () => void } = $props();
</script>

{#if error}
  <div class="notice" role="alert">
    <p>{error.message}</p>
    {#if retry}<button type="button" class="pill pill--small" onclick={retry}>Try again</button>{/if}
  </div>
{/if}
