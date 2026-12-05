<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { toast } from './toast.svelte.ts';

  let { text, label }: { text: string; label: string } = $props();

  async function copy() {
    try {
      await navigator.clipboard.writeText(text);
      toast(`Copied ${label}`);
    } catch {
      toast('Copying is blocked here. Select the text instead.');
    }
  }
</script>

<div class="copy">
  <pre class="code" aria-label={label}>{text}</pre>
  <button type="button" class="pill pill--small" aria-label="Copy {label}" onclick={copy}>Copy</button>
</div>
