<!-- SPDX-License-Identifier: AGPL-3.0-only
     The two shapes, large. They stand apart until a computer is connected, then slide together. -->
<script lang="ts">
  let { together = false }: { together?: boolean } = $props();
</script>

<svg class="pair-art" class:is-together={together} viewBox="0 0 166 100" aria-hidden="true">
  <circle class="art-you" cx="48" cy="50" r="46" fill="var(--you)" />
  <rect class="art-agent" x="70" y="4" width="92" height="92" rx="8" fill="var(--alone)" />
  <path class="art-both" d="M70 9.602A46 46 0 0 1 70 90.398Z" fill="var(--with)" />
</svg>
