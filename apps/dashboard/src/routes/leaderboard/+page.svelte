<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import Avatar from '#lib/components/Avatar.svelte';
  import { createMutation, createQuery, useQueryClient } from '@tanstack/svelte-query';
  import { api, unwrap } from '#lib/api/client.ts';
  import { duration } from '#lib/format.ts';
  import { keys } from '#lib/queries.ts';
  import Problem from '#lib/ui/Problem.svelte';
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

  // This week has no complete UTC day on a Monday. The page says so; it doesn't switch to the month.
  const mondayUtc = new Date().getUTCDay() === 1;
</script>

<svelte:head><title>Leaderboard · Tandem</title></svelte:head>

<main class="page" id="main" tabindex="-1">
  <div class="title-row">
    <h1>Leaderboard</h1>
    <Segmented bind:value={period} label="Period" options={[{ value: 'week', label: 'This week' }, { value: 'month', label: 'Last 30 days' }]} />
  </div>

  <section class="card panel" aria-labelledby="about">
    <h2 id="about">For fun</h2>
    <p>It doesn’t decide any reward. Totals come from each member’s own computer, so they can’t be fully verified.</p>
    <p>Only complete UTC days count: this week runs from Monday to yesterday, and the last 30 days end yesterday. Nobody’s activity today shows.</p>
  </section>

  {#if board.data}
    <section class="card panel" aria-label="Your place">
      {#if board.data.me}
        {#if board.data.me.rank}
          <p>You’re <strong>{board.data.me.rank}</strong> with <strong>{duration(board.data.me.seconds)}</strong>.</p>
        {:else}
          <p>You have no counted time in this period yet.</p>
        {/if}
        <button type="button" class="pill" onclick={() => join.mutate(false)} disabled={join.isPending}>Leave the leaderboard</button>
        <p>Other signed-in members see your name and total. Leaving removes you at once.</p>
      {:else}
        <p>You’re not on the leaderboard. Once you join, other signed-in members see your name and total.</p>
        <button type="button" class="pill pill--primary" onclick={() => join.mutate(true)} disabled={join.isPending}>Join the leaderboard</button>
      {/if}
      <Problem error={join.error} />
    </section>
  {/if}

  <Problem error={board.error} retry={() => board.refetch()} />

  {#if board.isPending}
    <Skeleton height="2.5rem" width="12rem" />
    <Skeleton height="10rem" index={1} />
  {:else if board.data}
    {#if board.data.entries.length}
      <section class="card panel" aria-label="Ranked members">
        <ol class="rows">
          {#each board.data.entries as entry (entry.handle)}
            <li>
              <span class="who"><Avatar name={entry.display_name} url={entry.avatar_url} size={28} /><b>{entry.rank}. {#if entry.public}<a href="/u/{entry.handle}">{entry.display_name}</a>{:else}{entry.display_name}{/if}</b></span>
              <strong>{duration(entry.seconds)}</strong>
            </li>
          {/each}
        </ol>
        {#if board.data.entries.length === 100}<p>Showing the top 100.</p>{/if}
      </section>
    {:else if period === 'week' && mondayUtc}
      <p class="empty">It’s Monday (UTC), so this week has no complete day yet. Its counted time appears from tomorrow.</p>
    {:else}
      <p class="empty">Nobody has counted time in this period yet.</p>
    {/if}
  {/if}
</main>
