<!-- SPDX-License-Identifier: AGPL-3.0-only
     An agent's mark: its own logo when Tandem knows it, otherwise its first letter. -->
<script lang="ts">
  import { MARKS, type Material } from '#lib/agents.ts';

  let { material, name }: { material: Material; name: string } = $props();
  const path = $derived(MARKS[material]);
</script>

{#if path}
  <svg class="agent-mark" viewBox="0 0 24 24" aria-hidden="true"><path fill="currentColor" d={path} /></svg>
{:else}
  <span class="agent-mark agent-mark--letter" aria-hidden="true">{name.slice(0, 1).toUpperCase()}</span>
{/if}
