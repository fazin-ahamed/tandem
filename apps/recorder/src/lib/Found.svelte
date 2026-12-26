<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<!-- The question about work found while paused. Only one answer deletes anything, and the note says which. -->
<script lang="ts">
  import Mark from './Mark.svelte';
  import Strip from './Strip.svelte';
  import { recorder } from './recorder.svelte.ts';
  import { agentName, clock, dur, type State } from './widget.ts';
  let { st }: { st: State & { held: NonNullable<State['held']> } } = $props();
  const amount = $derived(dur(Math.max(st.held.counted_ms, 60_000)));
</script>

<div class="found">
  <div class="found-head">
    <span class="found-icon"><Mark size={20} /></span>
    <div>
      <h1>Looks like you’re working</h1>
      <p>
        You've been active for <b class="num">{amount}</b> since you paused{#if st.held.project}, in <b>{st.held.project}</b>{/if}.{#if st.held.agent}{' '}{agentName(st.held.agent)} reported activity during this pause.{/if}
      </p>
    </div>
  </div>
  <Strip {st} />
  <p class="found-key spread"><span><i></i>Found while paused</span><span class="num">{clock(st.held.from_ms)} to {clock(st.held.to_ms)}</span></p>
  {#if recorder.failed}<p class="error" role="alert">{recorder.failed}</p>{/if}
  <div class="found-actions">
    {#if st.paused}
      <button class="btn btn-primary wide" disabled={recorder.busy} onclick={() => recorder.resume('add')}>Add {amount} and resume</button>
      <button class="btn" disabled={recorder.busy} onclick={() => recorder.resume('drop')}>Resume without it</button>
      <button class="btn" disabled={recorder.busy} onclick={recorder.keep}>Keep paused</button>
    {:else}
      <button class="btn btn-primary wide" disabled={recorder.busy} onclick={() => recorder.resume('add')}>Add {amount}</button>
      <button class="btn" disabled={recorder.busy} onclick={() => recorder.resume('drop')}>Discard it</button>
      <button class="btn" disabled={recorder.busy} onclick={recorder.keep}>Decide later</button>
    {/if}
  </div>
  <p class="found-note">Only {st.paused ? '“Resume without it”' : '“Discard it”'} deletes this work.</p>
</div>
