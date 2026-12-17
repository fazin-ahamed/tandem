<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import Avatar from '#lib/components/Avatar.svelte';
  import { page } from '$app/state';
  import { createQuery } from '@tanstack/svelte-query';
  import { api, ApiError, unwrap } from '#lib/api/client.ts';
  import Skeleton from '#lib/ui/Skeleton.svelte';

  const handle = $derived(page.params.handle ?? '');
  const profile = createQuery(() => ({
    queryKey: ['public', handle],
    queryFn: () => unwrap(api.GET('/api/v1/public/{handle}', { params: { path: { handle } } })),
    retry: false,
  }));
  const missing = $derived(profile.error instanceof ApiError && profile.error.status === 404);
</script>

<svelte:head><title>{profile.data?.display_name ?? handle} · Tandem</title></svelte:head>

<main class="center" id="main" tabindex="-1">
  {#if profile.data}
    <Avatar name={profile.data.display_name} url={profile.data.avatar_url} size={72} />
    <h1>{profile.data.display_name}</h1>
    {#if profile.data.display_name !== profile.data.handle}<p class="text-muted">@{profile.data.handle}</p>{/if}
    {#if profile.data.total_hours !== undefined && profile.data.total_hours !== null}
      <p><span class="big">{profile.data.total_hours}h</span><br /><span class="text-muted">Counted in the last year, up to yesterday</span></p>
    {/if}
    {#if profile.data.projects.length}
      <ul class="card panel rows w-full text-left">
        {#each profile.data.projects as name (name)}<li><b>{name}</b></li>{/each}
      </ul>
    {:else}
      <p class="text-muted">No public projects.</p>
    {/if}
  {:else if missing}
    <h1>No public profile</h1>
    <p class="text-muted">This handle doesn’t exist, or its owner keeps it private.</p>
  {:else if profile.error}
    <h1>Couldn’t load this profile</h1>
    <p class="text-muted">{profile.error.message}</p>
  {:else}
    <Skeleton height="2.5rem" width="12rem" />
    <Skeleton height="6rem" index={1} />
  {/if}
</main>
