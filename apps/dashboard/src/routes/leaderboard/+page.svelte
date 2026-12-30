<!-- SPDX-License-Identifier: AGPL-3.0-only
     Leaderboard: members who joined, ranked by counted time. Your row is marked, with the gap to the one above. -->
<script lang="ts">
  import Avatar from '#lib/components/Avatar.svelte';
  import { createMutation, createQuery, useQueryClient } from '@tanstack/svelte-query';
  import { api, unwrap } from '#lib/api/client.ts';
  import { duration } from '#lib/format.ts';
  import { keys, me as meQuery } from '#lib/queries.ts';
  import Problem from '#lib/ui/Problem.svelte';
  import Meter from '#lib/components/Meter.svelte';
  import Segmented from '#lib/ui/Segmented.svelte';
  import Skeleton from '#lib/ui/Skeleton.svelte';

  const client = useQueryClient();
  let period = $state<'week' | 'month'>('week');
  const board = createQuery(() => ({
    queryKey: [...keys.leaderboard, period],
    queryFn: () => unwrap(api.GET('/api/v1/leaderboard', { params: { query: { period } } })),
  }));
  const join = createMutation(() => ({
    mutationFn: (joined: boolean) => unwrap(api.PUT('/api/v1/me/leaderboard', { body: { joined } })),
    onSuccess: () => {
      client.invalidateQueries({ queryKey: keys.leaderboard });
      client.invalidateQueries({ queryKey: keys.me });
    },
  }));

  const member = createQuery(meQuery);
  const mine = $derived(board.data?.entries.findIndex((e) => e.handle === member.data?.handle) ?? -1);
  const ahead = $derived(mine > 0 ? board.data?.entries[mine - 1] : undefined);
  const top = $derived(Math.max(1, board.data?.entries[0]?.seconds ?? 1));

  // This week has no complete UTC day on a Monday. The page says so; it doesn't switch to the month.
  const mondayUtc = new Date().getUTCDay() === 1;
</script>

<svelte:head><title>Leaderboard · Tandem</title></svelte:head>

<main class="page wide leaderboard" id="main" tabindex="-1">
  <header class="page-head">
    <div>
      <h1>Leaderboard</h1>
      <p class="page-context">Members’ computers report these hours, so Tandem can’t fully verify them. Complete UTC days only. No rewards.</p>
    </div>
    <Segmented bind:value={period} label="Period" options={[{ value: 'week', label: 'This week' }, { value: 'month', label: 'Last 30 days' }]} />
  </header>

  {#if board.data}
    <section class="card standing" aria-label="Your place">
      {#if board.data.me}
        <div>
          <p class="rule">Your place</p>
          <p class="standing-big">{board.data.me.rank ? `#${board.data.me.rank}` : 'Not ranked'}<span>{board.data.me.rank ? duration(board.data.me.seconds) : 'No counted time yet'}</span></p>
          {#if ahead && board.data.me.rank}<p class="rule">{duration(ahead.seconds - board.data.me.seconds)} behind {ahead.display_name}</p>{/if}
        </div>
        <button type="button" class="device-remove" onclick={() => join.mutate(false)} disabled={join.isPending}>Leave</button>
      {:else}
        <div>
          <p class="standing-big">You’re not on it</p>
          <p class="rule">Joining shows your name and total to signed-in members. Leave any time.</p>
        </div>
        <button type="button" class="pill pill--primary" onclick={() => join.mutate(true)} disabled={join.isPending}>Join</button>
      {/if}
    </section>
    <Problem error={join.error} />
  {/if}

  <Problem error={board.error} retry={() => board.refetch()} />

  {#if board.isPending}
    <Skeleton height="10rem" />
  {:else if board.data}
    {#if board.data.entries.length}
      <ol class="open board" aria-label="Ranked members">
        {#each board.data.entries as entry, i (entry.handle)}
          <li class:is-me={i === mine}>
            <span class="board-rank">{entry.rank}</span>
            <Avatar name={entry.display_name} url={entry.avatar_url} size={30} me={i === mine} />
            <span class="board-who">
              {#if entry.public}<a href="/u/{entry.handle}">{entry.display_name}</a>{:else}{entry.display_name}{/if}
              {#if i === mine}<small>You</small>{/if}
            </span>
            <Meter zones={[{ kind: i === mine ? 'you' : 'plain', value: entry.seconds }]} of={top} />
            <strong>{duration(entry.seconds)}</strong>
          </li>
        {/each}
      </ol>
      {#if board.data.entries.length === 100}<p class="rule">Showing the top 100.</p>{/if}
    {:else if period === 'week' && mondayUtc}
      <p class="empty">It’s Monday (UTC), so this week has no complete day yet. Its counted time appears from tomorrow.</p>
    {:else}
      <p class="empty">Nobody has counted time in this period yet.</p>
    {/if}
  {/if}
</main>
