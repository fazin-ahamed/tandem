<!-- SPDX-License-Identifier: AGPL-3.0-only
     The words over anything that has a data-tip, in the site's own shape instead of the browser's grey box. A screen
     reader never meets them, so whatever they add has to be said on the page as well. -->
<script lang="ts">
  let tip = $state<{ text: string; middle: number; top: number; bottom: number } | null>(null);
  let width = $state(0);
  let height = $state(0);
  let room = $state(0);

  const left = $derived(tip ? Math.max(8, Math.min(tip.middle - width / 2, room - width - 8)) : 0);
  const top = $derived(tip ? (tip.top - height - 8 < 8 ? tip.bottom + 8 : tip.top - height - 8) : 0);

  function show(target: EventTarget | null) {
    const over = target instanceof Element ? target.closest<HTMLElement>('[data-tip]') : null;
    const text = over?.dataset.tip;
    if (!over || !text) return void (tip = null);
    const box = over.getBoundingClientRect();
    tip = { text, middle: box.left + box.width / 2, top: box.top, bottom: box.bottom };
  }
  const hide = () => (tip = null);
</script>

<svelte:window bind:innerWidth={room} onblur={hide} />
<svelte:document
  onpointerover={(event) => event.pointerType === 'mouse' && show(event.target)}
  onpointerdown={hide}
  onpointerleave={hide}
  onscrollcapture={hide}
  onfocusin={(event) => event.target instanceof Element && event.target.matches(':focus-visible') && show(event.target)}
  onfocusout={hide}
  onkeydown={(event) => event.key === 'Escape' && hide()}
/>

{#if tip}
  <div class="tip tip--loose" aria-hidden="true" bind:offsetWidth={width} bind:offsetHeight={height} style:left="{left}px" style:top="{top}px">{tip.text}</div>
{/if}
