<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  // Allo (SIL OFL 1.1), self-hosted from the build so the strict content security policy holds.
  import 'allo-font/allo-friendly.css';
  import '../app.css';
  import { afterNavigate, goto } from '$app/navigation';
  import { page } from '$app/state';
  import { QueryCache, QueryClient, QueryClientProvider } from '@tanstack/svelte-query';
  import { ApiError } from '#lib/api/client.ts';
  import Shell from '#lib/components/Shell.svelte';
  import { keys } from '#lib/queries.ts';
  import { signedIn } from '#lib/signedin.ts';

  let { children } = $props();

  // Pages anyone may open without signing in. The API reference reads a public document, so it is one of them.
  const open = (path: string) => path === '/login' || path === '/docs' || path.startsWith('/u/');

  // Keyboard and screen-reader users land at the top of the new page, not on the nav link that got them here.
  afterNavigate((nav) => {
    if (nav.type === 'enter' || nav.type === 'popstate') return;
    document.getElementById('main')?.focus({ preventScroll: true });
    window.scrollTo(0, 0);
  });

  let switchingHost = false;
  const client = new QueryClient({
    queryCache: new QueryCache({
      // The landing page uses this hint to offer the dashboard to returning members.
      onSuccess: (_data, query) => {
        if (query.queryKey[0] === keys.me[0]) signedIn(true);
      },
      onError: (error) => {
        if (error instanceof ApiError && error.status === 401) signedIn(false);
        if (error instanceof ApiError && error.status === 401 && !open(page.url.pathname)) {
          // Old recorders still open /pair on app. Try the main site's session before asking again.
          if (location.origin === 'https://app.tandem.fazin.surf') {
            if (switchingHost) return;
            switchingHost = true;
            const path = page.url.pathname === '/' ? '/dashboard' : page.url.pathname;
            location.replace('https://tandem.fazin.surf' + path + page.url.search + page.url.hash);
            return;
          }
          goto(`/login?next=${encodeURIComponent(page.url.pathname + page.url.search)}`, { replaceState: true });
        }
      },
    }),
    defaultOptions: {
      queries: {
        staleTime: 15_000,
        // Otherwise only the fields already read are watched. A condition such as `!a.data || !b.data` never reads
        // `b.data` while `a` is loading, so `b` arriving first went unseen and its page loaded forever.
        notifyOnChangeProps: 'all',
        retry: (count, error) => !(error instanceof ApiError && error.status > 0 && error.status < 500) && count < 2,
      },
    },
  });
</script>

<QueryClientProvider {client}>
  <Shell>{@render children()}</Shell>
</QueryClientProvider>
