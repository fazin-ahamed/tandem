<!-- SPDX-License-Identifier: AGPL-3.0-only
     One day on a clock, in two lanes: you and your agent. Green in both lanes is the time you rode together.
     The exact times sit in each stretch's tip. -->
<script lang="ts">
  import { createQuery } from '@tanstack/svelte-query';
  import { api, unwrap } from '#lib/api/client.ts';
  import { clockTime, dayLong, duration, spokenDuration } from '#lib/format.ts';
  import Problem from '#lib/ui/Problem.svelte';
  import Skeleton from '#lib/ui/Skeleton.svelte';
  import { frame, place, ticks, totals, type Segment } from '#lib/timeline.ts';
  import { edgeParam } from '#lib/week.ts';

  let { from, to, names }: { from: Date; to: Date; names: Map<string, string> } = $props();

  const edges = $derived(edgeParam([from, to]));
  const timeline = createQuery(() => ({
    queryKey: ['overview', 'timeline', edges],
    queryFn: () => unwrap(api.GET('/api/v1/timeline', { params: { query: { edges } } })),
    refetchInterval: 60_000,
  }));

  const segments = $derived(timeline.data?.segments ?? []);
  const view = $derived(frame(segments, from.getTime(), to.getTime()));
  const sums = $derived(totals(segments));
  // Read the clock again whenever new data arrives, so the marker moves with it.
  const now = $derived((timeline.dataUpdatedAt, Date.now()));
  const marker = $derived(now >= view[0] && now <= view[1] && now < to.getTime() ? ((now - view[0]) / (view[1] - view[0])) * 100 : null);
  const hour = new Intl.DateTimeFormat(undefined, { hour: 'numeric' });

  const lanes: { label: string; kinds: Segment['kind'][] }[] = [
    { label: 'You', kinds: ['you', 'with_agent'] },
    { label: 'Agent', kinds: ['with_agent', 'agent_alone'] },
  ];
  const TIME = { you: 'you', with_agent: 'with', agent_alone: 'alone' } as const;
  const words = { you: 'You', with_agent: 'With your agent', agent_alone: 'Agent running without you, not counted' };
  const seconds = (s: Segment) => (s.end_ms - s.start_ms) / 1000;
  const detail = (s: Segment) =>
    `${words[s.kind]} · ${names.get(s.project_id) ?? 'Project'} · ${clockTime.format(s.start_ms)} to ${clockTime.format(s.end_ms)} · ${duration(seconds(s))}${s.kind !== 'agent_alone' && s.counted_ms < s.end_ms - s.start_ms ? `, ${duration(s.counted_ms / 1000)} of it counted` : ''}`;
  const spoken = (label: string) =>
    label === 'You'
      ? `You: ${spokenDuration(sums.counted)} counted, ${spokenDuration(sums.withAgent)} of it with your agent`
      : `Agent: ${spokenDuration(sums.withAgent)} with you, ${spokenDuration(sums.alone)} without you, not counted`;
</script>

<section class="card timeline" aria-labelledby="timeline-title">
  <div class="card-head">
    <div>
      <h2 id="timeline-title">Timeline</h2>
      <p class="rule">{dayLong.format(from)}</p>
    </div>
    <p class="timeline-total">{#if timeline.data}{duration(sums.counted)} <small>counted</small>{/if}</p>
  </div>
  <Problem error={timeline.error} retry={() => timeline.refetch()} />
  {#if timeline.data}
    <div class="track">
      <div class="hours" aria-hidden="true">
        {#each ticks(view) as at (at)}<span style:left={`${((at - view[0]) / (view[1] - view[0])) * 100}%`}>{hour.format(at)}</span>{/each}
      </div>
      {#each lanes as lane (lane.label)}
        <span class="lane-label" aria-hidden="true">{lane.label}</span>
        <div class="lane" role="img" aria-label={spoken(lane.label)}>
          {#each segments.filter((s) => lane.kinds.includes(s.kind)) as s (`${s.kind}-${s.project_id}-${s.start_ms}`)}
            {@const at = place(s, view)}
            <i class="seg seg--{s.kind} time-{TIME[s.kind]}" style:left={`${at.left}%`} style:width={`${at.width}%`} title={detail(s)}></i>
          {/each}
        </div>
      {/each}
      {#if marker !== null}<span class="now" aria-hidden="true"><span style:left={`${marker}%`}></span></span>{/if}
    </div>
    <div class="legend">
      <span class="key">Your time</span>
      <span class="key key--tandem">With your agent</span>
      <span class="key key--solo">Agent without you</span>
      {#if !segments.length}<span>Nothing on this day.</span>{/if}
    </div>
  {:else if !timeline.error}
    <div class="mt-3"><Skeleton height="7.5rem" /></div>
  {/if}
</section>
