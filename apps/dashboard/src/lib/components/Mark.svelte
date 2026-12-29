<!-- SPDX-License-Identifier: AGPL-3.0-only
     Tandem's mark, saying who was there: the circle is you, the square is your agent, orange is both. Whoever is missing
     is a dashed outline. -->
<script lang="ts">
  let { you = true, agent = true }: { you?: boolean; agent?: boolean } = $props();
  const outline = { fill: 'none', stroke: 'var(--line-strong)', 'stroke-width': 5, 'stroke-dasharray': '11 9' };
</script>

<svg class="mark" viewBox="0 0 166 100" aria-hidden="true">
  {#if !you}<circle cx="48" cy="50" r="43.5" {...outline} />{/if}
  {#if !agent}<rect x="72.5" y="6.5" width="87" height="87" rx="8" {...outline} />{/if}
  {#if you}<circle cx="48" cy="50" r="46" fill="var(--you)" />{/if}
  {#if agent}<rect x="70" y="4" width="92" height="92" rx="8" fill="var(--alone)" />{/if}
  {#if you && agent}<path d="M70 9.602A46 46 0 0 1 70 90.398Z" fill="var(--with)" />{/if}
</svg>
