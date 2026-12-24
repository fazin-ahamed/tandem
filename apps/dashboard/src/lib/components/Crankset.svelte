<!-- SPDX-License-Identifier: AGPL-3.0-only
     The landing page's two cranks on one chain: yours is the big one, your agent's the small one. It turns slowly, at
     half the screen's rate, and stops out of sight or with reduced motion. -->
<script lang="ts">
  import { prefersReducedMotion } from 'svelte/motion';
  import { chainPath, chainPins, cogShape, drawChain, fitCanvas, GREEN, INK, IVORY, PINE, TAU, turnOf, type Cog, type Path } from '#lib/drivetrain.ts';

  let canvas = $state<HTMLCanvasElement>();

  $effect(() => {
    const el = canvas;
    if (!el) return;
    const still = prefersReducedMotion.current;
    let ctx: CanvasRenderingContext2D | null = null;
    let W = 0, H = 0, pitch = 0, pos = 0, then = 0, frame = 0, seen = false;
    let big: Cog, small: Cog, path: Path, shapes: Path2D[];
    const teeth = [30, 16];

    function layout() {
      W = el!.clientWidth;
      H = el!.clientHeight;
      if (!W || !H) return;
      ctx = fitCanvas(el!, W, H);
      const r = Math.min(W * 0.33, H * 0.36);
      pitch = (r * TAU) / teeth[0];
      big = { x: W * 0.62, y: H * 0.44, r, dir: 1 };
      small = { x: W * 0.22, y: H * 0.74, r: (teeth[1] * pitch) / TAU, dir: -1 };
      // In from the top edge, round both cogs, out through the bottom edge.
      path = chainPath([{ x: big.x + big.r, y: -pitch * 3, r: 0, dir: 1 }, big, small, { x: small.x - small.r, y: H + pitch * 3, r: 0, dir: 1 }]);
      shapes = [cogShape(teeth[0], pitch, 0), cogShape(teeth[1], pitch, 0)];
      draw();
    }
    const disc = (x: number, y: number, r: number, color: string) => {
      ctx!.fillStyle = color;
      ctx!.beginPath();
      ctx!.arc(x, y, r, 0, TAU);
      ctx!.fill();
    };
    function cog(c: Cog, shape: Path2D, holes: number, pedal: string) {
      const angle = turnOf(c, pitch, pos);
      ctx!.save();
      ctx!.translate(c.x, c.y);
      ctx!.rotate(angle);
      ctx!.fillStyle = PINE;
      ctx!.fill(shape);
      for (let i = 0; i < holes; i++) disc(c.r * 0.66 * Math.cos((i / holes) * TAU), c.r * 0.66 * Math.sin((i / holes) * TAU), c.r * (holes > 8 ? 0.14 : 0.19), GREEN);
      // Two cranks, half a turn apart, each with its pedal kept level.
      for (const [turn, color] of [[Math.PI, INK], [0, pedal]] as const) {
        const L = c.r * 0.8, x = L * Math.cos(turn), y = L * Math.sin(turn);
        ctx!.strokeStyle = INK;
        ctx!.lineCap = 'round';
        ctx!.lineWidth = pitch * 0.56;
        ctx!.beginPath();
        ctx!.moveTo(0, 0);
        ctx!.lineTo(x, y);
        ctx!.stroke();
        ctx!.save();
        ctx!.translate(x, y);
        ctx!.rotate(-angle);
        ctx!.fillStyle = color;
        ctx!.beginPath();
        ctx!.roundRect(-pitch * 0.95, -pitch * 0.31, pitch * 1.9, pitch * 0.62, pitch * 0.31);
        ctx!.fill();
        disc(0, 0, pitch * 0.13, color === INK ? GREEN : INK);
        ctx!.restore();
      }
      disc(0, 0, c.r * 0.4, INK);
      disc(0, 0, c.r * 0.09, GREEN);
      ctx!.restore();
    }
    function draw() {
      if (!ctx) return;
      ctx.clearRect(0, 0, W, H);
      cog(big, shapes[0], 10, IVORY);
      cog(small, shapes[1], 6, GREEN);
      drawChain(ctx, chainPins(path, pitch, pos), pitch, { color: INK, pin: GREEN });
    }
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

<canvas class="crankset" bind:this={canvas} aria-hidden="true"></canvas>
