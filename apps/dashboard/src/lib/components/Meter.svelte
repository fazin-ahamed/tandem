<!-- SPDX-License-Identifier: AGPL-3.0-only
     The mark, stretched: a pink pill for your time, a yellow block for the agent's, orange where one lies over the
     other. The words beside it carry the figures. -->
<script lang="ts" module>
  export type Zone = { kind: 'you' | 'with' | 'alone' | 'plain'; value: number };
</script>

<script lang="ts">
  let { zones, of }: { zones: Zone[]; of: number } = $props();

  const part = (kind: Zone['kind']) => (of > 0 ? Math.max(0, zones.find((z) => z.kind === kind)?.value ?? 0) / of : 0);
  const pct = (n: number) => `${Math.min(1, n) * 100}%`;
  const you = $derived(part('you'));
  const both = $derived(part('with'));
  const alone = $derived(part('alone'));
  const plain = $derived(part('plain'));
</script>

<span class="meter" aria-hidden="true">
  {#if alone}<i class="meter-its" class:is-only={!you && !both} style:--at={pct(you + both)} style:width={pct(alone)}></i>{/if}
  {#if you || both}<i class="meter-mine" style:width={pct(you + both)}>{#if both}<b style:left={pct(you / (you + both))}></b>{/if}</i>{/if}
  {#if plain}<i class="meter-mine is-plain" style:width={pct(plain)}></i>{/if}
</span>
