<!-- SPDX-License-Identifier: AGPL-3.0-only
     Light, dark or the computer's own setting, each shown as the page it gives you. -->
<script lang="ts">
  import { LOOKS, look } from '#lib/look.svelte.ts';

  const PAPER = {
    light: { page: '#fff9ec', line: '#eadfc6', ink: '#0f2a22' },
    dark: { page: '#0c1f19', line: '#1f3b32', ink: '#fff' },
  } as const;
  // Both streams, a row of dots at a time: height, where it ends, colour.
  const ROWS = [[35, 100, '#ff7db4'], [40, 100, '#ff7db4'], [45, 116, '#ff6a2b'], [50, 116, '#ffd93d'], [55, 116, '#ffd93d']] as const;
</script>

{#snippet paper(name: 'light' | 'dark')}
  {@const c = PAPER[name]}
  <rect width="160" height="96" fill={c.page} />
  <rect x="10" y="12" width="22" height="5" rx="2.5" fill={c.line} />
  <rect x="10" y="23" width="17" height="5" rx="2.5" fill={c.line} />
  <rect x="42" y="12" width="38" height="10" rx="2.5" fill={c.ink} />
  {#each ROWS as [y, until, colour] (y)}
    <path d="M44 {y}H{until}" stroke={colour} stroke-width="4" stroke-linecap="round" stroke-dasharray="0 5" />
  {/each}
  <circle cx="106" cy="39" r="11.5" fill="#ff7db4" />
  <rect x="118" y="39" width="21" height="21" rx="4.5" fill="#ffd93d" />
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
