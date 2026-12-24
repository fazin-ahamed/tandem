<!-- SPDX-License-Identifier: AGPL-3.0-only
     Tandem's own picture: one bike, two riders, on a road of chain. You steer in front, your agent pedals behind. An
     empty saddle means that rider isn't there. With `hill` it fills its box, riding over the top of a big wheel. -->
<script lang="ts">
  import { prefersReducedMotion } from 'svelte/motion';
  import { chainPath, chainPins, cogShape, drawBike, drawChain, fitCanvas, GREEN, INK, IVORY, PINE, TAU, turnOf, type Cog, type Path, type Riders } from '#lib/drivetrain.ts';

  let { riders = 'both', moving = false, hill = false, ground = 'ink' }: { riders?: Riders; moving?: boolean; hill?: boolean; ground?: 'ink' | 'green' } = $props();

  const PAINT = { ink: { color: IVORY, pin: INK }, green: { color: INK, pin: GREEN } };

  let canvas = $state<HTMLCanvasElement>();

  $effect(() => {
    const el = canvas;
    if (!el) return;
    const paint = PAINT[ground], still = prefersReducedMotion.current || !moving;
    let ctx: CanvasRenderingContext2D | null = null;
    let W = 0, H = 0, u = 0, pitch = 0, top = 0, cog: Cog | null = null, shape: Path2D | null = null, path: Path, pos = 3.4, then = 0, frame = 0, seen = false;

    function layout() {
      W = el!.clientWidth;
      H = el!.clientHeight;
      if (!W || !H) return;
      ctx = fitCanvas(el!, W, H);
      u = hill ? Math.min(46, W * 0.085, H * 0.12) : Math.min(W / 7.4, H / 6.1);
      pitch = hill ? Math.min(32, Math.max(20, W * 0.045)) : u * 0.62;
      if (hill) {
        // A chainring as wide as the box, so no edge of it is cut, with the chain over the top.
        const teeth = Math.floor((Math.PI * (W - pitch * 3)) / pitch), r = (teeth * pitch) / TAU;
        top = Math.max(u * 5.8, H * 0.5);
        cog = { x: W / 2, y: top + r, r, dir: 1 };
        shape = cogShape(teeth, pitch, 0);
        path = chainPath([{ x: cog.x - r, y: H + pitch * 3, r: 0, dir: 1 }, cog, { x: cog.x + r, y: H + pitch * 3, r: 0, dir: 1 }]);
      } else {
        top = H - pitch * 0.45;
        path = chainPath([{ x: -pitch, y: top, r: 0, dir: 1 }, { x: W + pitch, y: top, r: 0, dir: 1 }]);
      }
      draw();
    }
    function draw() {
      if (!ctx) return;
      ctx.clearRect(0, 0, W, H);
      if (cog && shape) {
        ctx.save();
        ctx.translate(cog.x, cog.y);
        ctx.rotate(turnOf(cog, pitch, pos));
        ctx.fillStyle = PINE;
        ctx.fill(shape);
        ctx.fillStyle = GREEN;
        ctx.beginPath();
        for (let i = 0; i < 12; i++) {
          const x = cog.r * 0.76 * Math.cos((i / 12) * TAU), y = cog.r * 0.76 * Math.sin((i / 12) * TAU);
          ctx.moveTo(x + cog.r * 0.09, y);
          ctx.arc(x, y, cog.r * 0.09, 0, TAU);
        }
        ctx.fill();
        ctx.restore();
      }
      drawChain(ctx, chainPins(path, pitch, pos), pitch, paint);
      drawBike(ctx, W / 2, top - pitch * 0.36 + (cog ? (2.45 * u) ** 2 / cog.r / 4 : 0), u, pos * 0.26, (pos * pitch) / u, riders, ground === 'ink');
    }
    // Half the screen's rate is plenty for a slow ride, and out of sight it stops.
    function step(now: number) {
      frame = seen && !still ? requestAnimationFrame(step) : 0;
      if (now - then < 30) return;
      pos += Math.min(0.05, (now - then) / 1000) * 1.6;
      then = now;
      draw();
    }
    const size = new ResizeObserver(layout);
    size.observe(el);
    const watch = new IntersectionObserver(([e]) => {
      seen = e.isIntersecting;
      if (seen && !still && !frame) frame = requestAnimationFrame(step);
    });
    watch.observe(el);
    return () => {
      size.disconnect();
      watch.disconnect();
      cancelAnimationFrame(frame);
    };
  });
</script>

<canvas class="bike" class:bike--hill={hill} bind:this={canvas} aria-hidden="true"></canvas>
