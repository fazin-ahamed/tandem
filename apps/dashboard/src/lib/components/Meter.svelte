<!-- SPDX-License-Identifier: AGPL-3.0-only
     Time laid end to end against `of`: pink for you, orange for you with an agent, yellow for the agent alone, which isn't
     counted. The words beside it carry the figures. -->
<script lang="ts" module>
  export type Zone = { kind: 'you' | 'with' | 'alone' | 'plain'; value: number };
</script>

<script lang="ts">
  let { zones, of }: { zones: Zone[]; of: number } = $props();
</script>

<span class="meter" aria-hidden="true">
  {#each zones as { kind, value } (kind)}
    {#if value > 0 && of > 0}<i class="time-{kind}" style:--part="{Math.min(100, (value / of) * 100)}%"></i>{/if}
  {/each}
</span>
