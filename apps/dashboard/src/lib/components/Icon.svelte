<!-- SPDX-License-Identifier: AGPL-3.0-only
     The few line icons the pages use, drawn on one 24px grid. -->
<script lang="ts">
  const PATHS = {
    overview: 'M4 4h6v6H4zM14 4h6v6h-6zM4 14h6v6H4zM14 14h6v6h-6z',
    podium: 'M3 20v-9h6v9m0 0V4h6v16m0 0v-6h6v6H3',
    settings: 'M3 7h4m4 0h10M3 17h10m4 0h4M11 7a2 2 0 1 1-4 0 2 2 0 0 1 4 0Zm6 10a2 2 0 1 1-4 0 2 2 0 0 1 4 0Z',
    clock: 'M12 7v5l3 2M21 12a9 9 0 1 1-18 0 9 9 0 0 1 18 0Z',
    pair: 'M9 11a3 3 0 1 0 0-6 3 3 0 0 0 0 6Zm7 0a3 3 0 1 0 0-6M3 19c.6-3 3-4.5 6-4.5s5.4 1.5 6 4.5m1-4.4c2.3.3 4.3 1.6 5 4.4',
    sunrise: 'M12 3v3m-7.8 1.2 2.1 2.1m11.4 0 2.1-2.1M3 17h18M7 17a5 5 0 0 1 10 0M5 21h14',
    calendar: 'M8 3v3m8-3v3M4 9h16M5 5h14a1 1 0 0 1 1 1v13a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1V6a1 1 0 0 1 1-1Z',
    plus: 'M12 5v14M5 12h14',
    download: 'M12 4v11m0 0-4-4m4 4 4-4M5 20h14',
    branch: 'M7 4v10m0 0a3 3 0 1 0 0 6 3 3 0 0 0 0-6Zm10-6a3 3 0 1 0 0-6 3 3 0 0 0 0 6Zm0 0c0 4-4 5-10 6',
    moon: 'M20 14.5A8 8 0 0 1 9.5 4 8 8 0 1 0 20 14.5Z',
    laptop: 'M5 6h14v9H5zM3 18h18',
    terminal: 'M4 5h16v14H4zM8 10l3 2-3 2m5 1h3',
    check: 'm5 12.5 4.5 4.5L19 7.5',
    chevron: 'm6 9 6 6 6-6',
    key: 'M15 7a4 4 0 1 1-3.9 4.9L4 19v2h3v-2h2v-2h2l1.1-1.1A4 4 0 0 1 15 7Zm1.5 2.5h.01',
  } as const;

  let { name, size = 18 }: { name: keyof typeof PATHS; size?: number } = $props();
</script>

<svg class="icon" width={size} height={size} viewBox="0 0 24 24" aria-hidden="true">
  <path d={PATHS[name]} fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" />
</svg>
