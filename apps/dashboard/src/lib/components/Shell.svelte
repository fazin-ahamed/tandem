<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { goto } from '$app/navigation';
  import { page } from '$app/state';
  import { createMutation, createQuery, useQueryClient } from '@tanstack/svelte-query';
  import type { Snippet } from 'svelte';
  import { api, unwrap } from '#lib/api/client.ts';
  import { me, methods, refreshCounted } from '#lib/queries.ts';
  import { toasts } from '#lib/ui/toast.svelte.ts';
  import { chosen } from '#lib/week-state.svelte.ts';
  import Avatar from './Avatar.svelte';
  import Brand from './Brand.svelte';

  let { children }: { children: Snippet } = $props();

  const path = $derived(page.url.pathname);
  const bare = $derived(path === '/login' || path.startsWith('/u/') || path.startsWith('/oauth/'));
  // The way-in pages bring their own frame, so the account app's navigation stays out of their way.
  const framed = $derived(!['/login', '/pair', '/setup'].includes(path));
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

  const signOut = createMutation(() => ({
    mutationFn: () => unwrap(api.POST('/api/v1/auth/logout')),
    onSuccess: () => {
      client.clear();
      goto('/login', { replaceState: true });
    },
  }));

  // The More menu closes once a page in it is chosen.
  let moreOpen = $state(false);
  $effect(() => {
    void path;
    moreOpen = false;
  });

  type Item = { href: string; label: string; active: boolean };
  // The chosen week travels between the pages that show it.
  const time = $derived<Item[]>([
    { href: `/${chosen.query}`, label: 'Overview', active: path === '/' },
    { href: `/projects${chosen.query}`, label: 'Projects', active: path.startsWith('/projects') },
    { href: `/sessions${chosen.query}`, label: 'Sessions', active: path === '/sessions' },
    { href: `/agents${chosen.query}`, label: 'Agents', active: path === '/agents' },
  ]);
  const account = $derived<Item[]>([
    { href: '/connections', label: 'Connections', active: path === '/connections' },
    { href: '/settings', label: 'Settings', active: path === '/settings' },
  ]);
  const more = $derived<Item[]>([
    { href: '/leaderboard', label: 'Leaderboard', active: path === '/leaderboard' },
    { href: '/developers', label: 'Developer apps', active: path === '/developers' },
    { href: '/docs', label: 'API', active: path === '/docs' },
    // Named by the server at start-up, and never by a member. The page checks again when it reads.
    ...(member.data?.operator ? [{ href: '/ops', label: 'Operations', active: path === '/ops' }] : []),
  ]);
</script>

{#snippet links(items: Item[], kind = '')}
  <ul class={kind}>
    {#each items as item (item.label)}
      <li><a class="rail-link" href={item.href} aria-current={item.active ? 'page' : undefined}>{item.label}</a></li>
    {/each}
  </ul>
{/snippet}

<a class="skip-link" href="#main">Skip to main content</a>
{#if framed}
  <div class="app" class:app--bare={bare}>
    <header class="rail">
      <Brand />
      {#if !bare}
        <nav class="tabs" aria-label="Main">
          {@render links(time)}
          {@render links(account, 'is-account')}
        </nav>
        <details class="rail-more" bind:open={moreOpen}>
          <summary>More</summary>
          <nav aria-label="More">{@render links(account, 'is-phone')}{@render links(more)}</nav>
        </details>
        {#if member.data}
          <div class="rail-who">
            <a class="who-link" href="/settings"><Avatar name={member.data.display_name} url={member.data.avatar_url} size={26} />{member.data.display_name}</a>
            <button type="button" onclick={() => signOut.mutate()} disabled={signOut.isPending}>Sign out</button>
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
