<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<!-- One app, two windows: the desktop window and the widget that opens from the tray. -->
<script lang="ts">
  import { onMount } from 'svelte';
  import Desktop from './lib/Desktop.svelte';
  import Widget from './lib/Widget.svelte';
  import { desktop, recorder } from './lib/recorder.svelte.ts';

  onMount(() => {
    const keys = (e: KeyboardEvent) => {
      if (e.key === 'Escape' && !desktop) void recorder.call('hide');
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 'd') {
        e.preventDefault();
        void recorder.open();
      }
    };
    window.addEventListener('keydown', keys);
    const stop = recorder.watch();
    return () => {
      window.removeEventListener('keydown', keys);
      stop();
    };
  });
</script>

{#if desktop}<Desktop />{:else}<Widget />{/if}
