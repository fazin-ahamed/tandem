<!-- SPDX-License-Identifier: AGPL-3.0-only
     The way-in pages: the brand, the route and the bike on green, the thing to do on ivory. The agent is already
     pedalling; the front seat stays free until this computer is connected. -->
<script lang="ts">
  import type { Snippet } from 'svelte';
  import type { Step } from '#lib/onboard.ts';
  import type { Riders } from '#lib/drivetrain.ts';
  import TandemBike from './TandemBike.svelte';
  import Brand from './Brand.svelte';

  let { steps = [], wide = false, riders = 'agent', children }: { riders?: Riders; steps?: Step[]; wide?: boolean; children: Snippet } = $props();
</script>

<div class="onboard" class:onboard--wide={wide}>
  <header class="onboard-side on-green">
    <Brand />
    <div>
      <p class="onboard-line">You pedal in front, your agent pedals in back.</p>
      {#if steps.length}
        <ol class="route" aria-label="Getting started">
          {#each steps as step, i (step.title)}
            <li data-state={step.state} aria-current={step.state === 'now' ? 'step' : undefined}>
              <span class="route-dot" aria-hidden="true">{step.state === 'done' ? '✓' : i + 1}</span>
              <span><strong>{step.title}{#if step.state === 'done'}<span class="sr-only"> (done)</span>{/if}</strong><small>{step.text}</small></span>
            </li>
          {/each}
        </ol>
      {/if}
    </div>
    <TandemBike hill moving {riders} ground="green" />
  </header>
  <main class="onboard-main on-ivory" id="main" tabindex="-1">
    <div class="onboard-column">{@render children()}</div>
  </main>
</div>
