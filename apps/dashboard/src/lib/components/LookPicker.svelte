<!-- SPDX-License-Identifier: AGPL-3.0-only
     Light, dark or the computer's own setting, each shown as the page it gives you. -->
<script lang="ts">
  import { LOOKS, look } from '#lib/look.svelte.ts';

  const PAPER = {
    light: { page: '#f6f8f5', card: '#fff', line: '#e2e9e4', hero: '#0f2a22' },
    dark: { page: '#0a1a15', card: '#10261f', line: '#1f3b32', hero: '#15312a' },
  } as const;
</script>

{#snippet paper(name: 'light' | 'dark')}
  {@const c = PAPER[name]}
  <rect width="160" height="96" fill={c.page} />
  <rect x="10" y="12" width="22" height="5" rx="2.5" fill={c.line} />
  <rect x="10" y="23" width="17" height="5" rx="2.5" fill={c.line} />
  <rect x="42" y="12" width="106" height="42" rx="5" fill={c.hero} />
  <rect x="78" y="33" width="38" height="10" rx="1.5" fill="#ffd93d" />
  <rect x="56" y="26" width="36" height="12" rx="6" fill="#ff7db4" />
  <path d="M78 33h13.9A6 6 0 0 1 86 38H78Z" fill="#ff6a2b" />
  <rect x="42.5" y="61.500" width="63" height="40" rx="5" fill={c.card} stroke={c.line} />
  <rect x="112.500" y="61.500" width="35" height="40" rx="5" fill={c.card} stroke={c.line} />
{/snippet}

<div class="looks" role="radiogroup" aria-label="Look">
  {#each LOOKS as option (option.value)}
    <label class="look">
      <input type="radio" name="look" value={option.value} bind:group={look.value} />
      <svg viewBox="0 0 160 96" aria-hidden="true">
        {#if option.value === 'auto'}
          <defs><clipPath id="look-half"><path d="M92 0H160V96H68Z" /></clipPath></defs>
          {@render paper('light')}
          <g clip-path="url(#look-half)">{@render paper('dark')}</g>
        {:else}{@render paper(option.value)}{/if}
      </svg>
      <span>{option.label}</span>
    </label>
  {/each}
</div>
