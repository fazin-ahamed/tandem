<!-- SPDX-License-Identifier: AGPL-3.0-only
     An agent's mark: its own logo when Tandem knows it, otherwise a terminal. -->
<script lang="ts">
  import { MARKS, type Material } from '#lib/agents.ts';

  let { material, name }: { material: Material; name: string } = $props();
  import { marks } from '#lib/marks.ts';
  const path = $derived(MARKS[material]);
</script>

{#if marks[name]}
  <span class="agent-mark brand-mark" style:mask-image={"url(/marks/"+marks[name]+".svg)"} aria-hidden="true"></span>
{:else if path}
  <svg class="agent-mark" viewBox="0 0 24 24" aria-hidden="true"><path fill="currentColor" d={path} /></svg>
{:else}
  <svg class="agent-mark" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" aria-hidden="true"><rect x="2" y="4" width="20" height="16" rx="4"/><path d="m6 9 3 3-3 3m6 0h5"/></svg>
{/if}
<style>.brand-mark { background:currentColor;mask-size:contain;mask-position:center;mask-repeat:no-repeat;display:inline-block }</style>
