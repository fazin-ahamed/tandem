<!-- SPDX-License-Identifier: AGPL-3.0-only
     The last few sittings, from today and the two days before. The same reads the Sessions page makes, so opening it
     afterwards costs nothing. -->
<script lang="ts">
  import { createQueries } from '@tanstack/svelte-query';
  import { api, unwrap } from '#lib/api/client.ts';
  import { clockTime, duration, monthDay } from '#lib/format.ts';
  import { kind, kindWord } from '#lib/session-list.ts';
  import { sessions, type Session } from '#lib/timeline.ts';
  import { edgeParam } from '#lib/week.ts';
  import Mark from './Mark.svelte';
  import Meter from './Meter.svelte';

  let { dates, names, href, limit = 5 }: { dates?:Date[]; names: Map<string, string>; href: string; limit?: number } = $props();

  const midnight = new Date();
  midnight.setHours(0, 0, 0, 0);
  const day = (back: number) => new Date(midnight.getFullYear(), midnight.getMonth(), midnight.getDate() - back);
  const spans = $derived.by(() => {
    if (!dates) return [0, 1, 2].map(back => [day(back), day(back - 1)]);
    const tail = dates.slice(-4);
    return tail.slice(1).map((end, i) => [tail[i], end]);
  });

  const reads = createQueries(() => ({
    queries: spans.map((span) => {
      const edges = edgeParam(span);
      return {
        queryKey: ['overview', 'timeline', edges],
        queryFn: () => unwrap(api.GET('/api/v1/timeline', { params: { query: { edges } } })),
      };
    }),
  }));

  const loading = $derived(reads.some((r) => r.isPending));
  const list = $derived(
    reads
      .flatMap((r) => sessions(r.data?.segments ?? []))
      .sort((a, b) => b.start - a.start)
      .slice(0, limit),
  );

  const longest = $derived(Math.max(1, ...list.map((s) => s.counted + s.alone)));

  function whenText(s: Session) {
    const start = new Date(s.start);
    const back = Math.round((midnight.getTime() - new Date(start).setHours(0, 0, 0, 0)) / 86_400_000);
    if (back <= 0) return `Today, ${clockTime.format(start)}`;
    if (back === 1) return `Yesterday, ${clockTime.format(start)}`;
    return monthDay.format(start);
  }
</script>

<section class="card recent" aria-labelledby="recent-title">
  <div class="card-head">
    <h2 id="recent-title">Recent sessions</h2>
    <a class="pill pill--small" {href}>View all</a>
  </div>
  {#if loading}
    <p class="empty">Loading</p>
  {:else if !list.length}
    <p class="empty">Nothing in the last three days.</p>
  {:else}
    <ul class="rides">
      {#each list as s (`${s.project}-${s.start}`)}
        {@const k = kind(s)}
        <li>
          <Mark you={s.counted > 0} agent={s.withAgent > 0 || !s.counted} />
          <span class="ride-what"><strong>{names.get(s.project) ?? 'Unnamed project'}</strong><small>{whenText(s)}</small></span>
          <Meter zones={[{ kind: 'you', value: s.counted - s.withAgent }, { kind: 'with', value: s.withAgent }, { kind: 'alone', value: s.alone }]} of={longest} />
          <span class="ride-time" class:is-quiet={k === 'alone'}>{duration(k === 'alone' ? s.alone || (s.end - s.start) / 1000 : s.counted)}<small>{kindWord(s)}</small></span>
        </li>
      {/each}
    </ul>
  {/if}
</section>
