<!-- SPDX-License-Identifier: AGPL-3.0-only
     The way-in pages: the brand and the route on one side, the thing to do on the other. -->
<script lang="ts">
  import type { Snippet } from 'svelte';
  import type { Step } from '#lib/onboard.ts';
  import Brand from './Brand.svelte';

  let { steps = [], wide = false, children }: { steps?: Step[]; wide?: boolean; children: Snippet } = $props();
</script>

<div class="onboard" class:onboard--wide={wide}>
  <header class="onboard-side">
    <Brand />
    <div>
      <p class="onboard-line">You steer, your agent pedals, <b>your time counts.</b></p>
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
    <svg class="onboard-mark" viewBox="0 0 24 24" aria-hidden="true"><path fill="currentColor" fill-rule="evenodd" d="M14.5 2h3a5.5 5.5 0 0 1 0 11H16a1 1 0 0 0-1 1v2.500a5.500 5.500 0 0 1-5.500 5.500h-3a5.5 5.5 0 0 1 0-11H8a1 1 0 0 0 1-1V7.500A5.500 5.500 0 0 1 14.500 2Zm.7 5.500a2.3 2.3 0 1 0 4.6 0a2.3 2.3 0 1 0-4.6 0Zm-11 9a2.3 2.3 0 1 0 4.6 0a2.3 2.3 0 1 0-4.6 0Z" /></svg>
  </header>
  <main class="onboard-main" id="main" tabindex="-1">
    <div class="onboard-column">{@render children()}</div>
  </main>
</div>
