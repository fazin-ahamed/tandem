<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  let { height = '1rem', width = '100%', index = 0 }: { height?: string; width?: string; index?: number } = $props();
</script>

<span class="skeleton" style:height style:width style:animation-delay="{index * 90}ms" aria-hidden="true"></span>
