<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import type { Schemas } from '#lib/api/client.ts';
  let { snapshot }: { snapshot: Schemas['ToolLimits'] | undefined } = $props();
  let now = $state(Date.now());
  $effect(() => {
    const reset = Math.min(...(snapshot?.windows ?? []).map(w => w.resets_at * 1000).filter(t => t > now));
    if (!Number.isFinite(reset)) return;
    const timer = setTimeout(() => now = Date.now(), Math.max(1, reset - Date.now()));
    return () => clearTimeout(timer);
  });
</script>

{#each snapshot?.windows ?? [] as item}
  {#if item.resets_at * 1000 > now}
    <div class="quota">
      <span>{item.minutes === 300 ? '5 hours' : 'Weekly'}</span>
      <strong>{100-item.used_percent}% left</strong>
      <progress value={100-item.used_percent} max="100" aria-label="Remaining {item.minutes === 300 ? 'five-hour' : 'weekly'} quota"></progress>
      <small>Resets {new Date(item.resets_at*1000).toLocaleString(undefined,{weekday:'short',hour:'numeric',minute:'2-digit'})}</small>
    </div>
  {/if}
{/each}

<style>
.quota { display:grid;grid-template-columns:1fr auto;gap:.3rem;margin-block:.65rem;color:var(--muted);font-size:.875rem }
strong {color:var(--ink);font-weight:600}
small,progress {grid-column:1/-1}
progress {appearance:none;height:10px;width:100%;border:none;border-radius:3px;background:var(--shell);overflow:hidden}
progress::-webkit-progress-bar {background:var(--shell)}
progress::-webkit-progress-value {border-radius:3px;background:var(--alone)}
progress::-moz-progress-bar {background:var(--alone)}
</style>
