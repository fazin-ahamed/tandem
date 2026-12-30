<!-- SPDX-License-Identifier: AGPL-3.0-only
     A sheet of dots that fills its box. What each dot shows comes from `dots`; this draws them, and sends a ripple
     through from where it is pressed. -->
<script lang="ts">
  import { look } from '#lib/look.svelte.ts';
  import type { Dot, Shade } from '#lib/dots.ts';

  let { dots, cell = 8 }: { dots: (width: number, height: number) => Dot[]; cell?: number } = $props();

  let canvas: HTMLCanvasElement;
  let width = $state(0);
  let height = $state(0);
  let dark = $state(false);
  /** Nothing is worked out or drawn until it is almost on screen: a page of sessions holds a sheet for every day. */
  let near = $state(false);
  let raf = 0;
  let drops: { x: number; y: number; at: number }[] = [];
  let born = 0;
  const calm = typeof matchMedia !== 'undefined' && matchMedia('(prefers-reduced-motion: reduce)').matches;
  const all = $derived(near && width && height ? dots(width, height) : []);
  const ARRIVE = 500;
  const RIPPLE = 1100;
  /** How far a ripple runs, and how wide its ring is to either side. */
  const RUN = 110;
  const RING = 34;
  /** Draw every dot next time. Otherwise only the upright strip that ripples can touch is drawn again, since the whole
   * sheet in every frame is too much for a slow computer. */
  let whole = true;

  $effect(() => {
    const scheme = matchMedia('(prefers-color-scheme: dark)');
    const read = () => (dark = scheme.matches);
    const size = new ResizeObserver(() => { width = canvas.clientWidth; height = canvas.clientHeight; });
    const seen = new IntersectionObserver((entries) => {
      if (!entries.some((entry) => entry.isIntersecting)) return;
      seen.disconnect();
      born = performance.now();
      near = true;
    }, { rootMargin: '200px' });
    read();
    scheme.addEventListener('change', read);
    size.observe(canvas);
    seen.observe(canvas);
    return () => { scheme.removeEventListener('change', read); size.disconnect(); seen.disconnect(); cancelAnimationFrame(raf); raf = 0; };
  });
  $effect(() => {
    void all; void dark; void look.value;
    whole = true;
    schedule();
  });

  const schedule = () => { raf ||= requestAnimationFrame(draw); };

  function draw(now: number) {
    raf = 0;
    const pen = canvas?.getContext('2d');
    if (!pen || !width || !near) return;
    const scale = Math.min(devicePixelRatio || 1, 2);
    if (canvas.width !== Math.round(width * scale) || canvas.height !== Math.round(height * scale)) {
      canvas.width = Math.round(width * scale);
      canvas.height = Math.round(height * scale);
      whole = true;
    }
    const arrived = calm ? 1 : Math.min(1, (now - born) / ARRIVE);
    whole ||= arrived < 1;
    // Ripples that have just ended still count here, so their dots are put back.
    const from = whole ? 0 : Math.floor(Math.min(...drops.map((drop) => drop.x)) - RUN - RING);
    const to = whole ? width : Math.ceil(Math.max(...drops.map((drop) => drop.x)) + RUN + RING);
    drops = drops.filter((drop) => now - drop.at < RIPPLE);
    pen.setTransform(scale, 0, 0, scale, 0, 0);
    pen.save();
    pen.beginPath();
    pen.rect(from, 0, to - from, height);
    pen.clip();
    pen.clearRect(from, 0, to - from, height);
    // One path a colour, so a few thousand dots cost four fills.
    const paths: Record<Shade, Path2D> = { you: new Path2D(), with: new Path2D(), alone: new Path2D(), water: new Path2D(), faint: new Path2D() };
    for (const dot of all) {
      if (dot.x < from - cell || dot.x > to + cell) continue;
      let size = dot.size * cell;
      let y = dot.y;
      if (arrived < 1 && dot.shade !== 'water') size *= Math.min(1, Math.max(0.3, arrived * 2 - dot.x / width));
      for (const drop of drops) {
        const age = (now - drop.at) / RIPPLE;
        const off = Math.hypot(dot.x - drop.x, dot.y - drop.y) - age * RUN;
        if (Math.abs(off) > RING) continue;
        const wave = Math.cos((off / RING) * (Math.PI / 2)) * (1 - age);
        size *= 1 + 0.3 * wave;
        y -= 2 * wave;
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
    pen.restore();
    whole = arrived < 1;
    if (arrived < 1 || drops.length) schedule();
  }

  /** Called by whoever holds the water, since what lies over it takes the pointer. */
  export function touch(event: PointerEvent) {
    if (calm) return;
    const box = canvas.getBoundingClientRect();
    drops = [...drops, { x: event.clientX - box.left, y: event.clientY - box.top, at: performance.now() }];
    schedule();
  }
</script>

<canvas class="water" bind:this={canvas} aria-hidden="true"></canvas>
