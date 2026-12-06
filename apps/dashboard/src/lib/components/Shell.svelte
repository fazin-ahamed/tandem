<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { page } from '$app/state';
  import { createQuery, useQueryClient } from '@tanstack/svelte-query';
  import type { Snippet } from 'svelte';
  import { me } from '#lib/queries.ts';
  import { toasts } from '#lib/ui/toast.svelte.ts';
  import Brand from './Brand.svelte';

  let { children }: { children: Snippet } = $props();

  const path = $derived(page.url.pathname);
  const bare = $derived(path === '/login' || path.startsWith('/u/') || path.startsWith('/oauth/'));
  // The way-in pages bring their own frame, so the account app's header stays out of their way.
  const framed = $derived(!['/login', '/pair', '/setup'].includes(path));
  const member = createQuery(() => ({ ...me(), enabled: !bare }));
  const client = useQueryClient();

  // The server says when a new revision is ready; the page then reads again. It sends no data itself.
  $effect(() => {
    if (!member.data) return;
    const stream = new EventSource('/api/v1/stream');
    stream.addEventListener('revision.changed', () => client.invalidateQueries());
    return () => stream.close();
  });

  const tabs = $derived([
    { href: '/', label: 'My week', active: (p: string) => p === '/' || p.startsWith('/projects') },
    { href: '/leaderboard', label: 'Leaderboard', active: (p: string) => p === '/leaderboard' },
    { href: '/settings', label: 'Settings', active: (p: string) => p === '/settings' },
    { href: '/developers', label: 'Developers', active: (p: string) => p === '/developers' },
    { href: '/docs', label: 'API', active: (p: string) => p === '/docs' },
    // Named by the server at start-up, and never by a member. The page checks again when it reads.
    ...(member.data?.operator ? [{ href: '/ops', label: 'Operations', active: (p: string) => p === '/ops' }] : []),
  ]);
</script>

<a class="skip-link" href="#main">Skip to main content</a>
{#if framed}
  <div class="shell">
    <header class="top">
      <Brand />
      {#if !bare}
        <nav class="tabs" aria-label="Main">
          {#each tabs as tab (tab.href)}
            <a class="tab" href={tab.href} aria-current={tab.active(path) ? 'page' : undefined}>{tab.label}</a>
          {/each}
        </nav>
      {/if}
    </header>
    {@render children()}
  </div>
{:else}
  {@render children()}
{/if}
<div aria-live="polite">
  {#if toasts.message}<div class="toast">{toasts.message}</div>{/if}
</div>
