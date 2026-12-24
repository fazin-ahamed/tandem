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

<main class="profile" id="main" tabindex="-1">
  {#if profile.data}
    <section class="card on-green profile-hero">
      <Avatar name={profile.data.display_name} url={profile.data.avatar_url} size={72} />
      <h1>{profile.data.display_name}</h1>
      {#if profile.data.display_name !== profile.data.handle}<p class="profile-handle">@{profile.data.handle}</p>{/if}
      {#if profile.data.total_hours !== undefined && profile.data.total_hours !== null}
        <p class="profile-hours"><span>{profile.data.total_hours}h</span> Counted in the last year, up to yesterday</p>
      {/if}
      <span class="profile-chain chain" aria-hidden="true"><i class="time-you" style:--part="100%"></i></span>
    </section>
    <section class="card on-ivory profile-projects" aria-labelledby="public-projects">
      <h2 id="public-projects">{profile.data.projects.length ? 'Public projects' : 'No public projects.'}</h2>
      {#if profile.data.projects.length}
        <ul class="bag">
          {#each profile.data.projects as name (name)}<li>{name}</li>{/each}
        </ul>
      {/if}
    </section>
  {:else if missing}
    <section class="card on-green profile-hero">
      <h1>No public profile</h1>
      <p>This handle doesn’t exist, or its owner keeps it private.</p>
    </section>
  {:else if profile.error}
    <section class="card on-green profile-hero">
      <h1>Couldn’t load this profile</h1>
      <p>{profile.error.message}</p>
    </section>
  {:else}
    <Skeleton height="16rem" />
    <Skeleton height="8rem" index={1} />
  {/if}
</main>
