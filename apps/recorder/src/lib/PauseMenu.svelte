<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<!-- Pause, and for how long, in one go. -->
<script lang="ts">
  import Kubai from './Kubai.svelte';
  let { disabled = false, onpick }: { disabled?: boolean; onpick: (minutes: number | null) => void } = $props();
  let open = $state(false);
  let root = $state<HTMLElement>();
  const choices = [
    { minutes: 30, label: 'For 30 minutes' },
    { minutes: 60, label: 'For 1 hour' },
    { minutes: 120, label: 'For 2 hours' },
    { minutes: null, label: 'Until I resume' },
  ];
  const items = () => [...(root?.querySelectorAll<HTMLButtonElement>('[role=menuitem]') ?? [])];

  $effect(() => {
    if (!open) return;
    items()[0]?.focus();
    const away = (e: PointerEvent) => {
      if (!root?.contains(e.target as Node)) open = false;
    };
    document.addEventListener('pointerdown', away);
    return () => document.removeEventListener('pointerdown', away);
  });

  function keys(e: KeyboardEvent) {
    if (!open) return;
    if (e.key === 'Escape') {
      e.stopPropagation();
      open = false;
      root?.querySelector<HTMLButtonElement>('[aria-haspopup]')?.focus();
    } else if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      e.preventDefault();
      const all = items();
      const i = all.indexOf(document.activeElement as HTMLButtonElement);
      all[(i + (e.key === 'ArrowDown' ? 1 : -1) + all.length) % all.length]?.focus();
    } else if (e.key === 'Tab') open = false;
  }
</script>

<!-- svelte-ignore a11y_no_static_element_interactions (keys reach here from the buttons inside) -->
<div class="menu" bind:this={root} onkeydown={keys}>
  <button class="btn" aria-haspopup="menu" aria-expanded={open} {disabled} onclick={() => (open = !open)}>
    <Kubai name="pause" size={14} />Pause<Kubai name="chevron-down" size={14} />
  </button>
  {#if open}
    <div class="menu-list" role="menu" aria-label="Pause recording">
      {#each choices as choice (choice.label)}
        <button role="menuitem" onclick={() => { open = false; onpick(choice.minutes); }}>{choice.label}</button>
      {/each}
    </div>
  {/if}
</div>
