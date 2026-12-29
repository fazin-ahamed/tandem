<!-- SPDX-License-Identifier: AGPL-3.0-only
     A page's title, its one line of context, the week it shows and the page's own buttons. -->
<script lang="ts">
  import type { Snippet } from 'svelte';
  import RangePicker from './RangePicker.svelte';

  let {
    title,
    dates,
    children,
    actions,
    nav = true,
  }: { title: string; dates: Date[]; children?: Snippet; actions?: Snippet; nav?: boolean } = $props();
</script>

<header class="page-head">
  <div>
    <h1>{title}</h1>
    {#if children}<div class="page-context">{@render children()}</div>{/if}
  </div>
  {#if nav || actions}
    <div class="head-actions">
      {#if nav}<RangePicker {dates} />{/if}
      {#if actions}{@render actions()}{/if}
    </div>
  {/if}
</header>
