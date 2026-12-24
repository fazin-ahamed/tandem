<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { page } from '$app/state';
  import { createQuery, useQueryClient } from '@tanstack/svelte-query';
  import type { Snippet } from 'svelte';
  import { me, methods, refreshCounted } from '#lib/queries.ts';
  import { toasts } from '#lib/ui/toast.svelte.ts';
  import { chosen } from '#lib/week-state.svelte.ts';
  import Avatar from './Avatar.svelte';
  import Icon from './Icon.svelte';
  import Brand from './Brand.svelte';

  let { children }: { children: Snippet } = $props();

  const path = $derived(page.url.pathname);
  const bare = $derived(path === '/login' || path.startsWith('/u/') || path.startsWith('/oauth/'));
  // The way-in pages bring their own frame, so the account app's navigation stays out of their way.
  const framed = $derived(!['/login', '/pair', '/setup', '/oauth/authorize'].includes(path));
  const member = createQuery(() => ({ ...me(), enabled: !bare }));
  const client = useQueryClient();
  // Whether the hours on every page are a model's estimate, which a reader has to know before trusting them.
  const server = createQuery(() => ({ ...methods(), staleTime: 300_000 }));

  // The server says when a new count is ready; only what was counted is read again. It sends no data itself.
  $effect(() => {
    if (!member.data) return;
    const stream = new EventSource('/api/v1/stream');
    stream.addEventListener('revision.changed', () => refreshCounted(client));
    return () => stream.close();
  });

  type Item = { icon: 'overview' | 'clock' | 'podium' | 'settings'; href: string; label: string; active: boolean };
  // Four places. Projects and sessions open from Overview; computers, apps and the API live in Settings. The chosen
  // week travels between the pages that show it.
  const items = $derived<Item[]>([
    { href: `/dashboard${chosen.query}`, label: 'Overview', icon: 'overview', active: path === '/' || path === '/dashboard' || path.startsWith('/projects') || path === '/agents' },
    { href: `/sessions${chosen.query}`, label: 'Sessions', icon: 'clock', active: path === '/sessions' },
    { href: '/leaderboard', label: 'Leaderboard', icon: 'podium', active: path === '/leaderboard' },
    { href: '/settings', label: 'Settings', icon: 'settings', active: path === '/settings' || path === '/developers' || path === '/ops' },
  ]);
</script>

{#snippet links(items: Item[])}
  <ul>
    {#each items as item (item.label)}
      <li><a class="rail-link" href={item.href} aria-current={item.active ? 'page' : undefined}><Icon name={item.icon} size={19} /><span>{item.label}</span></a></li>
    {/each}
  </ul>
{/snippet}

<a class="skip-link" href="#main">Skip to main content</a>
{#if framed}
  <div class="app" class:app--bare={bare}>
    <header class="rail">
      <Brand />
      {#if !bare}
        <nav class="tabs" aria-label="Main">{@render links(items)}</nav>
        {#if member.data}
          <div class="rail-who">
            <a class="who-link" href="/settings"><Avatar name={member.data.display_name} url={member.data.avatar_url} size={28} /><span class="who-name">{member.data.display_name}</span></a>
          </div>
        {/if}
      {/if}
    </header>
    <div class="app-main">
      {#if server.data?.model_estimated}
        <p class="estimate-note" role="note">
          Hours here are estimated by a model{server.data.model_synthetic ? ' trained on made-up data. Its accuracy on real work is not known' : ''}.
        </p>
      {/if}
      {@render children()}
    </div>
  </div>
{:else}
  {@render children()}
{/if}
<div aria-live="polite">
  {#if toasts.message}<div class="toast">{toasts.message}</div>{/if}
</div>
