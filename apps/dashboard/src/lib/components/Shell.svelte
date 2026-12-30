<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { page } from '$app/state';
  import { createQuery, useQueryClient } from '@tanstack/svelte-query';
  import type { Snippet } from 'svelte';
  import { me, methods, refreshCounted } from '#lib/queries.ts';
  import Tips from '#lib/ui/Tips.svelte';
  import { toasts } from '#lib/ui/toast.svelte.ts';
  import { chosen } from '#lib/week-state.svelte.ts';
  import Avatar from './Avatar.svelte';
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

  // Drawn heavier than the line icons, so they hold up at the size of a sidebar label.
  const GLYPHS = {
    overview: '<circle cx="8.5" cy="12" r="6"/><rect x="11" y="6" width="11" height="12" rx="1.5"/>',
    sessions: '<path d="M4 8h9" stroke-width="5"/><path d="M11 16h9" stroke-width="5" stroke-linecap="butt"/>',
    board: '<path d="M5 20v-6M12 20V5M19 20v-9" stroke-width="4"/>',
    review: '<path d="m4 12.5 5 5L20 6.5" stroke-width="4"/>',
    settings: '<path d="M4 8h7M17 8h3M4 16h3M13 16h7"/><circle cx="14" cy="8" r="2.6"/><circle cx="10" cy="16" r="2.6"/>',
  } as const;
  type Item = { icon: keyof typeof GLYPHS; href: string; label: string; active: boolean; count?: number };
  // Four places. Projects and tools open from Overview; computers, apps and the API live in Settings. The chosen
  // week travels between the pages that show it. People who review for a program get a fifth.
  const reviews = $derived(member.data?.operator || typeof member.data?.review?.waiting === 'number');
  const items = $derived<Item[]>([
    { href: `/dashboard${chosen.query}`, label: 'Overview', icon: 'overview', active: path === '/' || path === '/dashboard' || path.startsWith('/projects') || path.startsWith('/send') || path === '/agents' },
    { href: `/sessions${chosen.query}`, label: 'Sessions', icon: 'sessions', active: path === '/sessions' },
    { href: '/leaderboard', label: 'Leaderboard', icon: 'board', active: path === '/leaderboard' },
    ...(reviews ? [{ href: '/review', label: 'Review', icon: 'review' as const, active: path.startsWith('/review'), count: member.data?.review?.waiting ?? 0 }] : []),
    { href: '/settings', label: 'Settings', icon: 'settings', active: path === '/settings' || path === '/developers' || path === '/ops' },
  ]);
</script>

{#snippet links(items: Item[])}
  <ul>
    {#each items as item (item.label)}
      <li><a class="rail-link" href={item.href} aria-current={item.active ? 'page' : undefined}><svg width="19" height="19" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">{@html GLYPHS[item.icon]}</svg><span>{item.label}</span>{#if item.count}<b class="rail-count">{item.count}<span class="sr-only"> waiting</span></b>{/if}</a></li>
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
            <a class="who-link" href="/settings"><Avatar name={member.data.display_name} url={member.data.avatar_url} size={30} me /><span class="who-name">{member.data.display_name}</span></a>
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
<Tips />
<div aria-live="polite">
  {#if toasts.message}<div class="toast">{toasts.message}{#if toasts.action}<button type="button" onclick={() => { toasts.message = ''; toasts.action?.run(); }}>{toasts.action.label}</button>{/if}</div>{/if}
</div>
