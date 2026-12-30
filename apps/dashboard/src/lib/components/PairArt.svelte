<!-- SPDX-License-Identifier: AGPL-3.0-only
     The two of them on the water, each leaving a stream of their own colour. -->
<script lang="ts">
  import Pal from './Pal.svelte';
  import Water from './Water.svelte';
  import type { Dot } from '#lib/dots.ts';

  let { asleep = false }: { asleep?: boolean } = $props();

  function streams(width: number, height: number): Dot[] {
    const out: Dot[] = [];
    const cell = width < 420 ? 8 : 10;
    const row = cell * 0.87;
    const thick = height * 0.21;
    for (let r = 0, rest = row / 2 - height * 0.4; rest < height * 1.2; r++, rest += row)
      for (let x = r % 2 ? cell : cell / 2; x < width; x += cell) {
        const along = x / width;
        const drop = Math.max(0, along - 0.42) * height * 0.35;
        const y = rest - height * 0.2 * Math.sin(along * 3.4) + 5 * Math.sin(x * 0.03) + drop;
        const off = rest - height * 0.72;
        const mine = along < 0.44 && off > -thick * 0.78 && off < thick * 0.22;
        const its = along < 0.7 && off > -thick * 0.22 && off < thick * 0.78;
        const shore = Math.min(1, along * 8, (1 - along) * 8);
        const bank = Math.min(shore, 1.2 - Math.abs(off) / (height * 0.42), y / 24, (height - y) / 24);
        if (mine || its) out.push({ x, y, shade: mine && its ? 'with' : mine ? 'you' : 'alone', size: (0.35 + 0.04 * Math.sin(x * 0.04 + rest * 0.06)) * Math.min(1, 0.3 + along * 5) });
        else if (bank > 0.1) out.push({ x, y, shade: 'water', size: (0.12 + 0.04 * Math.sin(x * 0.03 + rest * 0.05)) * bank });
      }
    return out;
  }
</script>

<div class="pair-art" aria-hidden="true">
  <Water dots={streams} />
  <Pal who="you" {asleep} />
  <Pal who="agent" />
</div>
