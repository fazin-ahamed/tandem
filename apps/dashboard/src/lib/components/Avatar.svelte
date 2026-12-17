<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<!-- A member's Slack picture, or their first letter on a soft ground when there is none or it fails to load. -->
<script lang="ts">
  let { name, url, size = 28 }: { name: string; url?: string | null; size?: number } = $props();
  let failed = $state(false);
  // The picture is decoration beside the name, so a screen reader hears the name once.
  const initial = $derived([...name.trim()][0]?.toUpperCase() ?? '?');
</script>

<span class="avatar" style:--size="{size}px" aria-hidden="true">
  {#if url && !failed}
    <img src={url} alt="" width={size} height={size} loading="lazy" decoding="async" referrerpolicy="no-referrer" onerror={() => (failed = true)} />
  {:else}
    {initial}
  {/if}
</span>

<style>
  .avatar {
    display: inline-grid;
    place-items: center;
    flex: none;
    inline-size: var(--size);
    block-size: var(--size);
    border-radius: 50%;
    overflow: hidden;
    background: var(--brand-soft);
    color: var(--brand);
    font-size: calc(var(--size) * 0.42);
    font-weight: 700;
    line-height: 1;
    vertical-align: middle;
  }
  img { inline-size: 100%; block-size: 100%; object-fit: cover; }
</style>
