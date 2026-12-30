<!-- SPDX-License-Identifier: AGPL-3.0-only
     The way-in pages: the steps across the top, the thing to do over the landing page's water with the two of them on it,
     and the rest under that. -->
<script lang="ts">
  import { onMount, type Snippet } from 'svelte';
  import type { Step } from '#lib/onboard.ts';
  import Brand from './Brand.svelte';
  import Pal from './Pal.svelte';

  let {
    steps = [],
    tall = false,
    head,
    children,
  }: { steps?: Step[]; /** The first screen is all there is to do, so it may fill the window. */ tall?: boolean; head: Snippet; children?: Snippet } = $props();

  // The landing page's own script, which draws the canvas and a character in every .slot.
  onMount(() => {
    const script = document.createElement('script');
    script.src = '/water.js?v=3';
    document.head.append(script);
    return () => {
      script.remove();
      (window as { water?: { stop(): void } }).water?.stop();
      document.documentElement.classList.remove('still');
    };
  });
</script>

<div class="gate" class:gate--tall={tall || !children}>
  <canvas id="water" aria-hidden="true"></canvas>
  <header class="gate-bar">
    <Brand />
    {#if steps.length}
      <ol class="route" aria-label="Getting started">
        {#each steps as step, i (step.title)}
          {#if i}<li class="route-link" aria-hidden="true"></li>{/if}
          <li data-state={step.state} aria-current={step.state === 'now' ? 'step' : undefined}>
            <span class="route-dot" aria-hidden="true">{step.state === 'done' ? '✓' : i + 1}</span>
            <strong>{step.title}{#if step.state === 'done'}<span class="sr-only"> (done)</span>{/if}</strong>
          </li>
        {/each}
      </ol>
    {/if}
  </header>
  <main id="main" class="gate-main" tabindex="-1">
    <section class="gate-hero">
      <div class="gate-copy say">{@render head()}</div>
      <!-- Without WebGL, the two of them as pictures. -->
      <div class="gate-pals" aria-hidden="true"><Pal who="you" /><Pal who="agent" /></div>
    </section>
    {#if children}<section class="gate-body"><div class="gate-column">{@render children()}</div></section>{/if}
  </main>
</div>
