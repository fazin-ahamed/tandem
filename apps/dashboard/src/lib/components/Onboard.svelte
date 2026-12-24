<!-- SPDX-License-Identifier: AGPL-3.0-only
     The way-in pages, laid out as the landing page is: the route as a chain across the top, a green hero with the thing
     to do beside the drivetrain or the bike, and an ivory band under it for the rest. -->
<script lang="ts">
  import type { Snippet } from 'svelte';
  import type { Step } from '#lib/onboard.ts';
  import type { Riders } from '#lib/drivetrain.ts';
  import Crankset from './Crankset.svelte';
  import TandemBike from './TandemBike.svelte';
  import Brand from './Brand.svelte';

  let {
    steps = [],
    art = 'bike',
    riders = 'agent',
    head,
    children,
  }: { steps?: Step[]; art?: 'bike' | 'crank'; riders?: Riders; head: Snippet; children?: Snippet } = $props();
</script>

<div class="gate on-green">
  <header class="gate-bar">
    <Brand />
    {#if steps.length}
      <ol class="route" aria-label="Getting started">
        {#each steps as step, i (step.title)}
          {#if i}<li class="route-link chain" aria-hidden="true"><i class={step.state === 'next' ? 'time-alone' : 'time-with'} style:--part="100%"></i></li>{/if}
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
      <div class="gate-art">
        {#if art === 'crank'}<Crankset />{:else}<TandemBike hill moving {riders} ground="green" />{/if}
      </div>
    </section>
    {#if children}<section class="gate-body on-ivory"><div class="gate-column">{@render children()}</div></section>{/if}
  </main>
</div>
