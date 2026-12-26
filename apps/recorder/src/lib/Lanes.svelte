<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<!-- Today to the minute: your time on top, your agent's below. Pointing at a block says what it was. -->
<script lang="ts">
  import { clock, dur, hourMarks, nowAt, place, stripWindow, type Kind, type Segment, type State } from './widget.ts';
  let { st }: { st: State } = $props();
  const frame = $derived(stripWindow(st));
  const now = $derived(nowAt(frame, st.now_ms));
  let over = $state<Segment | null>(null);
  const rows: { name: string; kinds: Kind[] }[] = [
    { name: 'You', kinds: ['you', 'with_agent'] },
    { name: 'Agent', kinds: ['with_agent', 'agent_alone'] },
  ];
  const says: Record<Kind, string> = { you: 'just you', with_agent: 'you with your agent', agent_alone: 'agent alone, not counted' };
  const shaded = $derived(
    [
      st.paused?.since_ms ? { kind: 'paused', at: place(st.paused.since_ms, st.now_ms, frame) } : null,
      st.held ? { kind: 'found', at: place(st.held.from_ms, st.held.to_ms, frame) } : null,
    ].filter((s) => s?.at),
  );
</script>

<section class="card lanes" aria-labelledby="lanes-title">
  <header class="card-head">
    <h2 id="lanes-title">Timeline</h2>
    {#if over}
      <p class="num">{clock(over.start_ms)} to {clock(over.end_ms)} · {dur(over.end_ms - over.start_ms)} · {says[over.kind]}</p>
    {:else}
      <p class="legend"><span class="key you">You</span><span class="key with">With your agent</span><span class="key alone">Agent alone</span></p>
    {/if}
  </header>
  <div class="lane-grid">
    {#each rows as row (row.name)}
      <span class="lane-name">{row.name}</span>
      <div class="track" role="img" aria-label="{row.name}: {dur(st.segments.filter((s) => row.kinds.includes(s.kind)).reduce((sum, s) => sum + s.end_ms - s.start_ms, 0))} today">
        {#each shaded as s (s!.kind)}<i class="shade {s!.kind}" style:left="{s!.at!.left}%" style:width="{s!.at!.width}%"></i>{/each}
        {#each st.segments.filter((s) => row.kinds.includes(s.kind)) as s, i (i)}
          {@const at = place(s.start_ms, s.end_ms, frame)}
          {#if at}
            <i class="seg {s.kind}" style:left="{at.left}%" style:width="{at.width}%" role="presentation" onpointerenter={() => (over = s)} onpointerleave={() => (over = null)}></i>
          {/if}
        {/each}
        {#if now !== null}<i class="lane-now" style:left="{now * 100}%"></i>{/if}
      </div>
    {/each}
    <span></span>
    <div class="hour-marks" aria-hidden="true">{#each hourMarks(frame) as mark (mark.at)}<span style:left="{mark.left}%">{mark.label}</span>{/each}</div>
  </div>
</section>
