<!-- SPDX-License-Identifier: AGPL-3.0-only
     Behaviour adapted from @fsquare/ui's Dialog (built on BoardUI's modal, MIT): it condenses in from a slightly
     smaller, blurred panel and leaves the same way. Bits UI handles focus, Escape and scroll lock. -->
<script lang="ts">
  import { Dialog } from 'bits-ui';
  import type { Snippet } from 'svelte';

  let {
    open = $bindable(false),
    title,
    description = '',
    required = false,
    children,
  }: {
    open?: boolean;
    title: string;
    description?: string;
    /** Stays open against Escape and an outside press, such as while a secret is shown once. */
    required?: boolean;
    children: Snippet;
  } = $props();
</script>

<Dialog.Root bind:open>
  <Dialog.Portal>
    <Dialog.Overlay class="overlay" />
    <Dialog.Content
      class="dialog"
      escapeKeydownBehavior={required ? 'ignore' : 'close'}
      interactOutsideBehavior={required ? 'ignore' : 'close'}
    >
      <Dialog.Title level={2}>{#snippet child({ props })}<h2 {...props}>{title}</h2>{/snippet}</Dialog.Title>
      {#if description}<Dialog.Description>{#snippet child({ props })}<p {...props}>{description}</p>{/snippet}</Dialog.Description>{/if}
      {@render children()}
    </Dialog.Content>
  </Dialog.Portal>
</Dialog.Root>
