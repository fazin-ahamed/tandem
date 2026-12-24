<!-- SPDX-License-Identifier: AGPL-3.0-only
     Time laid end to end against `of`: ivory for you, green for you with an agent, hollow for the agent alone, which
     isn't counted. It is a chain cut to whole links, or a plain `bar` where the exact length matters. One element a
     stretch: the links are a mask in the stylesheet. The words beside it carry the figures. -->
<script lang="ts" module>
  export type Zone = { kind: 'you' | 'with' | 'alone' | 'plain'; value: number };
</script>

<script lang="ts">
  let { zones, of, bar = false }: { zones: Zone[]; of: number; bar?: boolean } = $props();
</script>

<span class="meter" class:chain={!bar} aria-hidden="true">
  {#each zones as { kind, value } (kind)}
    {#if value > 0 && of > 0}<i class="time-{kind}" style:--part="{Math.min(100, (value / of) * 100)}%"></i>{/if}
  {/each}
</span>
