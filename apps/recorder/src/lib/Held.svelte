<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { recorder } from './recorder.svelte.ts';
  import { dur, type State } from './widget.ts';
  let { st }: { st: State } = $props();
</script>

{#if st.held && !st.paused}
  <button class="held" onclick={() => (recorder.choosing = true)}>
    <span><b class="num">{dur(Math.max(st.held.counted_ms, 60_000))}</b> held from your pause</span><span>Review</span>
  </button>
{/if}
