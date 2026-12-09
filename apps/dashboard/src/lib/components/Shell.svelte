<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { page } from '$app/state';
  import { createQuery, useQueryClient } from '@tanstack/svelte-query';
  import type { Snippet } from 'svelte';
  import { api, unwrap } from '#lib/api/client.ts';
  import { me } from '#lib/queries.ts';
  import { toasts } from '#lib/ui/toast.svelte.ts';
  import Brand from './Brand.svelte';

  let { children }: { children: Snippet } = $props();

  const path = $derived(page.url.pathname);
  const bare = $derived(path === '/login' || path.startsWith('/u/') || path.startsWith('/oauth/'));
  // The way-in pages bring their own frame, so the account app's navigation stays out of their way.
  const framed = $derived(!['/login', '/pair', '/setup'].includes(path));
  const member = createQuery(() => ({ ...me(), enabled: !bare }));
  const client = useQueryClient();
  // Whether the hours on every page are a model's estimate, which a reader has to know before trusting them.
  const server = createQuery(() => ({ queryKey: ['auth-methods'], queryFn: () => unwrap(api.GET('/api/v1/auth/methods')), staleTime: 300_000 }));

  // The server says when a new revision is ready; the page then reads again. It sends no data itself.
  $effect(() => {
    if (!member.data) return;
    const stream = new EventSource('/api/v1/stream');
    stream.addEventListener('revision.changed', () => client.invalidateQueries());
    return () => stream.close();
  });

  type Item = { href: string; label: string; active?: boolean };
  const groups = $derived<{ title: string; items: Item[] }[]>([
    {
      title: 'Your time',
      items: [
        { href: '/', label: 'Overview', active: path === '/' },
        { href: '/projects', label: 'Projects', active: path.startsWith('/projects') },
        { href: '/activity', label: 'Activity', active: path === '/activity' },
        { href: '/leaderboard', label: 'Leaderboard', active: path === '/leaderboard' },
      ],
    },
    {
      title: 'Connect',
      items: [
        { href: '/setup', label: 'Add a computer' },
        { href: '/settings#editors', label: 'Integrations' },
        { href: '/developers', label: 'Developer apps', active: path === '/developers' },
        { href: '/docs', label: 'API', active: path === '/docs' },
      ],
    },
    {
      title: 'Account',
      items: [
        { href: '/settings', label: 'Settings', active: path === '/settings' },
        // Named by the server at start-up, and never by a member. The page checks again when it reads.
        ...(member.data?.operator ? [{ href: '/ops', label: 'Operations', active: path === '/ops' }] : []),
      ],
    },
  ]);
</script>

<a class="skip-link" href="#main">Skip to main content</a>
{#if framed}
  <div class="app" class:app--bare={bare}>
    <header class="rail">
      <Brand />
      {#if !bare}
        <nav aria-label="Main">
          {#each groups as group (group.title)}
            <div class="rail-group">
              <p class="rail-title">{group.title}</p>
              <ul>
                {#each group.items as item (item.href)}
                  <li><a class="rail-link" href={item.href} aria-current={item.active ? 'page' : undefined}>{item.label}</a></li>
                {/each}
              </ul>
            </div>
          {/each}
        </nav>
        {#if member.data}<p class="rail-who">{member.data.display_name}</p>{/if}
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
