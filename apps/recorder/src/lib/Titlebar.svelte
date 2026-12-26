<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<!-- The desktop window draws its own top bar, so it matches the rest instead of the system's white one. macOS keeps
     its own buttons, over the sidebar. -->
<script lang="ts">
  import { getCurrentWindow } from '@tauri-apps/api/window';
  import { mac, tauri } from './recorder.svelte.ts';
  const win = () => (tauri ? getCurrentWindow() : null);
</script>

<div class="titlebar" data-tauri-drag-region>
  {#if !mac}
    <button aria-label="Minimize" onclick={() => win()?.minimize()}><svg viewBox="0 0 10 10" aria-hidden="true"><path d="M0 5h10" /></svg></button>
    <button aria-label="Maximize" onclick={() => win()?.toggleMaximize()}><svg viewBox="0 0 10 10" aria-hidden="true"><path d="M.5.5h9v9h-9z" /></svg></button>
    <button class="close" aria-label="Close" onclick={() => win()?.close()}><svg viewBox="0 0 10 10" aria-hidden="true"><path d="M0 0l10 10M10 0L0 10" /></svg></button>
  {/if}
</div>
