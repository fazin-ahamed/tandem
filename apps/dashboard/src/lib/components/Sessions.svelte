<!-- SPDX-License-Identifier: AGPL-3.0-only
     One day as sittings: when, on which project, and who was working. It claims nothing about what was done. -->
<script lang="ts">
  import { createQuery } from '@tanstack/svelte-query';
  import { api, unwrap } from '#lib/api/client.ts';
  import { clockTime, dayLong, duration } from '#lib/format.ts';
  import Problem from '#lib/ui/Problem.svelte';
  import Skeleton from '#lib/ui/Skeleton.svelte';
  import { sessions, type Session } from '#lib/timeline.ts';
  import { edgeParam } from '#lib/week.ts';

  let { from, to, names }: { from: Date; to: Date; names: Map<string, string> } = $props();

  const edges = $derived(edgeParam([from, to]));
  const timeline = createQuery(() => ({
    queryKey: ['overview', 'timeline', edges],
    queryFn: () => unwrap(api.GET('/api/v1/timeline', { params: { query: { edges } } })),
  }));
  const found = $derived(sessions(timeline.data?.segments ?? []));

  const who = (s: Session) => {
    if (!s.counted) return 'Agent running without you';
    if (!s.withAgent && !s.alone) return 'You';
    return s.alone ? 'You, with agent work that carried on alone' : 'You and your agent';
  };
</script>

<section class="card panel" aria-labelledby="sessions-title">
  <h2 id="sessions-title">Sittings on {dayLong.format(from)}</h2>
  <Problem error={timeline.error} retry={() => timeline.refetch()} />
  {#if !timeline.data}
    {#if !timeline.error}<Skeleton height="6rem" />{/if}
  {:else if found.length}
    <ul class="rows">
      {#each found as session (`${session.project}-${session.start}`)}
        <li>
          <span>
            <b><a href="/projects/{session.project}">{names.get(session.project) ?? 'Project'}</a></b>
            <small>{clockTime.format(session.start)} to {clockTime.format(session.end)} · {who(session)}</small>
            {#if session.alone}<small>{duration(session.alone)} of agent time without you, not counted</small>{/if}
          </span>
          <span class="sessions-time">{duration(session.counted)}</span>
        </li>
      {/each}
    </ul>
  {:else}
    <p>Nothing recorded on this day.</p>
  {/if}
</section>
