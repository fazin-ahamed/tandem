<!-- SPDX-License-Identifier: AGPL-3.0-only
     A sheet of dots that fills its box. What each dot shows comes from `dots`; this draws them, and lets the pointer
     send a ripple through. -->
<script lang="ts">
  import { look } from '#lib/look.svelte.ts';
  import type { Dot, Shade } from '#lib/dots.ts';

  let { dots, cell = 8 }: { dots: (width: number, height: number) => Dot[]; cell?: number } = $props();

  let canvas: HTMLCanvasElement;
  let width = $state(0);
  let height = $state(0);
  let dark = $state(false);
  let raf = 0;
  let drops: { x: number; y: number; at: number }[] = [];
  let born = 0;
  let last = { x: -999, y: -999 };
  const calm = typeof matchMedia !== 'undefined' && matchMedia('(prefers-reduced-motion: reduce)').matches;
  const all = $derived(width && height ? dots(width, height) : []);
  const ARRIVE = 700;
  const RIPPLE = 1100;

  $effect(() => {
    const scheme = matchMedia('(prefers-color-scheme: dark)');
    const read = () => (dark = scheme.matches);
    const size = new ResizeObserver(() => { width = canvas.clientWidth; height = canvas.clientHeight; });
    read();
    scheme.addEventListener('change', read);
    size.observe(canvas);
    born = performance.now();
    return () => { scheme.removeEventListener('change', read); size.disconnect(); cancelAnimationFrame(raf); raf = 0; };
  });
  $effect(() => {
    void all; void dark; void look.value;
    schedule();
  });

  const schedule = () => { raf ||= requestAnimationFrame(draw); };

  function draw(now: number) {
    raf = 0;
    const pen = canvas?.getContext('2d');
    if (!pen || !width) return;
    const scale = Math.min(devicePixelRatio || 1, 2);
    if (canvas.width !== Math.round(width * scale) || canvas.height !== Math.round(height * scale)) {
      canvas.width = Math.round(width * scale);
      canvas.height = Math.round(height * scale);
    }
    pen.setTransform(scale, 0, 0, scale, 0, 0);
    pen.clearRect(0, 0, width, height);
    drops = drops.filter((drop) => now - drop.at < RIPPLE);
    const arrived = calm ? 1 : Math.min(1, (now - born) / ARRIVE);
    // One path a colour, so a few thousand dots cost four fills.
    const paths: Record<Shade, Path2D> = { you: new Path2D(), with: new Path2D(), alone: new Path2D(), water: new Path2D(), faint: new Path2D() };
    for (const dot of all) {
      let size = dot.size * cell;
      let y = dot.y;
      if (arrived < 1 && dot.shade !== 'water') size *= Math.min(1, Math.max(0.3, arrived * 2 - dot.x / width));
      for (const drop of drops) {
        const age = (now - drop.at) / RIPPLE;
        const off = Math.hypot(dot.x - drop.x, dot.y - drop.y) - age * 110;
        if (Math.abs(off) > 34) continue;
        const wave = Math.cos((off / 34) * (Math.PI / 2)) * (1 - age);
        size *= 1 + 0.5 * wave;
        y -= 3 * wave;
      }
      paths[dot.shade].moveTo(dot.x + size, y);
      paths[dot.shade].arc(dot.x, y, size, 0, Math.PI * 2);
    }
    const style = getComputedStyle(canvas);
    const inks = { water: ['--ink', 0.26], faint: ['--ink', 0.13], alone: ['--alone', 1], you: ['--you', 1], with: ['--with', 1] } as const;
    for (const shade of ['water', 'faint', 'alone', 'you', 'with'] as const) {
      pen.globalAlpha = inks[shade][1];
      pen.fillStyle = shade === 'water' || shade === 'faint' ? style.color : style.getPropertyValue(inks[shade][0]);
      pen.fill(paths[shade]);
    }
    if (arrived < 1 || drops.length) schedule();
  }

  /** Called by whoever holds the water, since what lies over it takes the pointer. */
  export function touch(event: PointerEvent) {
    if (calm) return;
    const box = canvas.getBoundingClientRect();
    const x = event.clientX - box.left;
    const y = event.clientY - box.top;
    if (event.type === 'pointermove' && Math.hypot(x - last.x, y - last.y) < 46) return;
    last = { x, y };
    drops = [...drops.slice(-4), { x, y, at: performance.now() }];
    schedule();
  }
</script>

<canvas class="water" bind:this={canvas} aria-hidden="true"></canvas>
