<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { setFilters, type Filters } from './desk.ts';
  let { children } = $props();
  // Keep search text in this desk only. It never goes into a URL, browser storage or a request.
  const filters = $state<Filters>({ section: 'waiting', search: '', program: '', order: 'queue' });
  setFilters(filters);
</script>

{@render children()}

<style>
  :global(.review-tabs) { display: flex; flex-wrap: wrap; gap: 0 1.3rem; border-block-end: 1px solid var(--line); }
  :global(.review-tabs button) { display: inline-flex; align-items: center; gap: .45rem; padding: .7rem .15rem; color: var(--muted); font-weight: 600; font-size: .94rem; border-bottom: 3px solid transparent; }
  :global(.review-tabs button[aria-pressed="true"]) { border-color: var(--ink); color: var(--ink); }
  :global(.review-tabs button:hover) { color: var(--ink); }
  :global(.review-panel) { background: var(--card); border: 1px solid var(--line); border-radius: 16px; min-width: 0; overflow-wrap: anywhere; }
  @media (max-width: 35rem) {
    :global(.review-tabs) { gap: 0 .75rem; }
    :global(.review-tabs button) { font-size: .85rem; }
  }
</style>
