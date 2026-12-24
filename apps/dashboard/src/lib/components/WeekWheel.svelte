<!-- SPDX-License-Identifier: AGPL-3.0-only
     The Overview's drivetrain. The week is a seven-speed, one cog a day, with the shown day wide and bright. The chain
     that turns it runs back under the total, and there it is the shown time: solid counts, hollow doesn't. It is drawn
     when something changes and otherwise costs nothing. The canvas fills the nearest positioned box; the spot in the
     layout says where the wheel goes. -->
<script lang="ts">
  import { createQueries } from '@tanstack/svelte-query';
  import type { Snippet } from 'svelte';
  import { prefersReducedMotion } from 'svelte/motion';
  import { api, unwrap } from '#lib/api/client.ts';
  import { chainPath, chainPins, cogShape, drawChain, drawWeek, fitCanvas, GREEN, INK, IVORY, MOSS, TAU, turnOf, weekRings, weekShapes, type Cog, type Paint, type Path, type Ride, type WeekShapes } from '#lib/drivetrain.ts';
  import { edgeParam } from '#lib/week.ts';
  import type { Zone } from './Meter.svelte';

  let {
    dates,
    day,
    ready,
    zones,
    onpick,
    children,
  }: { dates: Date[] | null; day: number; ready: boolean; zones: Zone[]; onpick: (day: number) => void; children: Snippet } = $props();

  // The page reads the shown day. The others follow it, once each, so the faint rings never hold anything up.
  const past = $derived((dates ?? []).slice(0, 7).flatMap((d, i) => (d.getTime() <= Date.now() ? [i] : [])));
  const reads = createQueries(() => ({
    queries: past.map((i) => {
      const edges = edgeParam([dates![i], dates![i + 1]]);
      return {
        queryKey: ['overview', 'timeline', edges],
        queryFn: () => unwrap(api.GET('/api/v1/timeline', { params: { query: { edges } } })),
        enabled: (query: { state: { data: unknown } }) => ready && query.state.data === undefined,
      };
    }),
  }));
  const week = $derived.by((): Ride[][] => {
    const out: Ride[][] = Array.from({ length: 7 }, () => []);
    past.forEach((i, n) => {
      const from = dates![i].getTime(), span = dates![i + 1].getTime() - from;
      out[i] = (reads[n]?.data?.segments ?? []).map((s) => ({ start: (s.start_ms - from) / span, end: (s.end_ms - from) / span, kind: s.kind }));
    });
    return out;
  });

  const hour = new Intl.DateTimeFormat(undefined, { hour: 'numeric' });
  const labels = [0, 6, 12, 18].map((h) => hour.format(new Date(2026, 0, 1, h)));
  const METAL: Paint = { color: '#4a5d51', pin: INK };
  const PAINT: Record<Zone['kind'], Paint> = {
    you: { color: IVORY, pin: INK },
    with: { color: GREEN, pin: INK },
    alone: { color: GREEN, pin: INK, hollow: true },
    plain: METAL,
  };

  let canvas = $state<HTMLCanvasElement>();
  let spot = $state<HTMLDivElement>();
  type Scene = { ctx: CanvasRenderingContext2D; W: number; H: number; pitch: number; wheel: Cog; path: Path; left: number; cog: Path2D; shapes: WeekShapes };
  let scene: Scene | null = null;
  // Links the chain has travelled, and where it is headed. It coasts there and stops.
  let pos = 0, goal = 0, then = 0, frame = 0;
  // How far each ring is open.
  let open: number[] = Array(7).fill(0);
  const target = (i: number) => (i === day ? 1 : 0);

  function layout() {
    const box = canvas?.parentElement?.getBoundingClientRect();
    const at = spot?.getBoundingClientRect();
    if (!canvas || !box?.width || !at?.width) return;
    const ctx = fitCanvas(canvas, box.width, box.height);
    if (!ctx) return;
    const W = box.width, pitch = Math.min(34, Math.max(19, W * 0.022));
    const teeth = Math.round((Math.PI * at.width) / pitch), r = (teeth * pitch) / TAU;
    const wheel: Cog = { x: at.left - box.left + at.width / 2, y: at.top - box.top + at.height / 2, r, dir: 1 };
    // Beside the total the chain drops in from the top edge; stacked under it, from the right edge.
    const beside = wheel.x > W * 0.6;
    const path = chainPath([
      beside ? { x: wheel.x + r, y: -pitch * 3, r: 0, dir: 1 } : { x: W + pitch * 3, y: wheel.y - r * 0.8, r: 0, dir: 1 },
      wheel,
      { x: -pitch * 3, y: wheel.y + r, r: 0, dir: 1 },
    ]);
    const left = parseFloat(getComputedStyle(canvas.parentElement!).paddingInlineStart) || 0;
    scene = { ctx, W, H: box.height, pitch, wheel, path, left, cog: cogShape(teeth, pitch, r * 0.88), shapes: weekShapes(r, pitch) };
    draw();
  }

  function draw() {
    if (!scene) return;
    const { ctx, W, H, pitch, wheel, path, left } = scene;
    ctx.clearRect(0, 0, W, H);
    ctx.save();
    ctx.translate(wheel.x, wheel.y);
    const angle = turnOf(wheel, pitch, pos);
    if (dates) {
      const today = past[past.length - 1] ?? 0, from = dates[today].getTime(), at = (Date.now() - from) / (dates[today + 1].getTime() - from);
      drawWeek(ctx, wheel.r, scene.shapes, angle, week, open, labels, at > 0 && at < 1 ? { day: today, at } : null);
    } else {
      ctx.rotate(angle);
      ctx.fillStyle = MOSS;
      ctx.fill(scene.cog, 'evenodd');
    }
    ctx.restore();

    const pins = chainPins(path, pitch, pos);
    const y = wheel.y + wheel.r, band = pitch, right = wheel.x;
    const total = zones.reduce((sum, z) => sum + z.value, 0);
    const clip = (rects: [number, number, number, number][], paint: Paint) => {
      ctx.save();
      ctx.beginPath();
      for (const rect of rects) ctx.rect(...rect);
      ctx.clip();
      drawChain(ctx, pins, pitch, paint);
      ctx.restore();
    };
    if (!total) return clip([[0, 0, W, H]], METAL);
    clip([[0, 0, W, y - band], [0, y - band, left, band * 2], [right, y - band, W - right, band * 2]], METAL);
    let x = left;
    for (const { kind, value } of zones) {
      const w = (value / total) * (right - left);
      if (w > 0) clip([[x, y - band, w, band * 2]], PAINT[kind]);
      x += w;
    }
  }

  function step(now: number) {
    const ease = 1 - Math.exp(-Math.min(0.05, (now - then) / 1000) * 8);
    pos += (goal - pos) * ease;
    open = open.map((o, i) => o + (target(i) - o) * ease);
    then = now;
    frame = 0;
    if (Math.abs(goal - pos) < 0.02 && open.every((o, i) => Math.abs(target(i) - o) < 0.01)) {
      pos = goal;
      open = open.map((_, i) => target(i));
    } else frame = requestAnimationFrame(step);
    draw();
  }

  $effect(() => {
    if (!canvas?.parentElement) return;
    const watch = new ResizeObserver(layout);
    watch.observe(canvas.parentElement);
    document.fonts?.ready.then(layout);
    return () => {
      watch.disconnect();
      cancelAnimationFrame(frame);
      frame = 0;
    };
  });
  $effect(() => {
    void [week, zones, dates];
    draw();
  });
  // Another day turns the wheel a few teeth and opens its ring.
  let shown: number | undefined;
  $effect(() => {
    const at = dates?.[day]?.getTime();
    if (shown === undefined || prefersReducedMotion.current) {
      open = open.map((_, i) => target(i));
      draw();
    } else if (at !== shown) {
      goal += at !== undefined && at < shown ? -5 : 5;
      then = performance.now();
      frame ||= requestAnimationFrame(step);
    }
    shown = at;
  });
  // A ring can be pressed as well as its day's button.
  $effect(() => {
    const el = spot;
    if (!el || !dates) return;
    const press = (e: MouseEvent) => {
      if (!scene) return;
      const box = el.getBoundingClientRect();
      const d = Math.hypot(e.clientX - box.left - box.width / 2, e.clientY - box.top - box.height / 2);
      const i = d < scene.shapes.inner ? -1 : weekRings(scene.shapes, open).findIndex((ring) => d < ring.edge);
      if (past.includes(i)) onpick(i);
    };
    el.addEventListener('click', press);
    return () => el.removeEventListener('click', press);
  });
</script>

<canvas class="hero-canvas" bind:this={canvas} aria-hidden="true"></canvas>
<div class="wheel-spot" class:is-week={dates} bind:this={spot}><div>{@render children()}</div></div>
