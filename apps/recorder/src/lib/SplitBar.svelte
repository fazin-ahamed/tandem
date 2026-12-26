<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<!-- The day's time in three links: you, you with your agent, and the agent alone, which is hollow and not counted. -->
<script lang="ts">
  import { dur, type State } from './widget.ts';
  let { day }: { day: State['day'] } = $props();
  const parts = $derived(
    [
      { kind: 'you', ms: day.you_ms },
      { kind: 'with', ms: day.with_agent_ms },
      { kind: 'alone', ms: day.agent_alone_ms },
    ].filter((p) => p.ms > 0),
  );
</script>

<div
  class="split"
  class:is-empty={!parts.length}
  role="img"
  aria-label="You alone {dur(day.you_ms)}, with your agent {dur(day.with_agent_ms)}, agent alone {dur(day.agent_alone_ms)}"
>
  {#each parts as part (part.kind)}<i class={part.kind} style:flex-grow={part.ms}></i>{/each}
</div>
