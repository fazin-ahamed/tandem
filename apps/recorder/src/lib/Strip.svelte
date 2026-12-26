<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<!-- Today in half hours: your time on top, your agent working with you below. -->
<script lang="ts">
  import { cells, nowAt, stripWindow, ticks, type State } from './widget.ts';
  let { st }: { st: State } = $props();
  const frame = $derived(stripWindow(st));
  const lanes = $derived(cells(st, frame));
  const now = $derived(nowAt(frame, st.now_ms));
</script>

<div class="strip" role="img" aria-label="Today in half hours: your time on top, your agent with you below">
  <div class="strip-lane"><span>You</span><div class="strip-cells">{#each lanes.you as c, i (i)}<i class={c}></i>{/each}</div></div>
  <div class="strip-lane"><span>Agent</span><div class="strip-cells">{#each lanes.agent as c, i (i)}<i class={c}></i>{/each}</div></div>
  <div class="strip-ticks">{#each ticks(frame) as t, i (i)}<span>{t}</span>{/each}</div>
  {#if now !== null && !st.held}<div class="strip-now"><i style:left="{now * 100}%"></i></div>{/if}
</div>
