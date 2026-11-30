<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import '../app.css';
  import { goto } from '$app/navigation';
  import { page } from '$app/state';
  import { QueryCache, QueryClient, QueryClientProvider } from '@tanstack/svelte-query';
  import { ApiError } from '#lib/api/client.ts';
  import Shell from '#lib/components/Shell.svelte';

  let { children } = $props();

  // Pages anyone may open without signing in.
  const open = (path: string) => path === '/login' || path.startsWith('/u/');

  const client = new QueryClient({
    queryCache: new QueryCache({
      onError: (error) => {
        if (error instanceof ApiError && error.status === 401 && !open(page.url.pathname)) {
          goto(`/login?next=${encodeURIComponent(page.url.pathname + page.url.search)}`, { replaceState: true });
        }
      },
    }),
    defaultOptions: {
      queries: {
        staleTime: 15_000,
        retry: (count, error) => !(error instanceof ApiError && error.status > 0 && error.status < 500) && count < 2,
      },
    },
  });
</script>

<QueryClientProvider {client}>
  <Shell>{@render children()}</Shell>
</QueryClientProvider>
