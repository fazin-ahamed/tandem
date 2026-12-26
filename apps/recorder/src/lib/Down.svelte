<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { recorder } from './recorder.svelte.ts';
  let { error }: { error: string } = $props();
</script>

<div class="down">
  <h1>The recorder isn’t answering</h1>
  <p>{error}</p>
  <p>Tandem's tray needs the <code>tandem</code> command. Install it, then run <code>tandem setup</code>.</p>
  <button class="btn btn-primary" onclick={() => recorder.call('state')}>Try again</button>
</div>
