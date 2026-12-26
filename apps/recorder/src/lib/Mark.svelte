<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { TANDEM_MARK } from './widget.ts';
  let { size = 20 }: { size?: number } = $props();
</script>

<svg class="mark" width={size} height={size} viewBox="0 0 24 24" aria-hidden="true"><path fill="currentColor" fill-rule="evenodd" d={TANDEM_MARK} /></svg>
