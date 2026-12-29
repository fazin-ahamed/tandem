<!-- SPDX-License-Identifier: AGPL-3.0-only
     The way-in pages: the steps across the top, the thing to do beside the two shapes, and a band under it for the rest. -->
<script lang="ts">
  import type { Snippet } from 'svelte';
  import type { Step } from '#lib/onboard.ts';
  import PairArt from './PairArt.svelte';
  import Brand from './Brand.svelte';

  let {
    steps = [],
    together = false,
    head,
    children,
  }: { steps?: Step[]; together?: boolean; head: Snippet; children?: Snippet } = $props();
</script>

<div class="gate">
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
  <main id="main" class="gate-main" class:gate-main--solo={!children} tabindex="-1">
    <section class="gate-hero">
      <div class="gate-copy">{@render head()}</div>
      <div class="gate-art"><PairArt {together} /></div>
    </section>
    {#if children}<section class="gate-body"><div class="gate-column">{@render children()}</div></section>{/if}
  </main>
</div>
