<!-- SPDX-License-Identifier: AGPL-3.0-only
     Time as smooth hills: your time stands above the line, pink on your own and orange with your agent, and what the
     agent did by itself hangs below it in yellow. The hills stay where they are. Only the light and the soft shapes
     behind them follow the pointer. -->
<script lang="ts">
  import { look } from '#lib/look.svelte.ts';
  import { smooth, type Band } from '#lib/bands.ts';

  let { bands, behind, mark = null, whole = false }: {
    /** The hills for a given width, left to right. */ bands: (width: number) => Band[];
    /** Hills shown only as a shadow, under the others. */ behind?: (width: number) => Band[];
    /** Where the marker stands, from 0 to 1. */ mark?: number | null;
    /** Heights run from 0 to 1 instead of up to the highest one. */ whole?: boolean;
  } = $props();

  let canvas: HTMLCanvasElement;
  let width = $state(0);
  let height = $state(0);
  let dark = $state(false);
  /** Nothing is worked out or drawn until it is almost on screen: Sessions holds one of these for every day. */
  let near = $state(false);
  let raf = 0;
  let last = 0;
  let born = 0;
  let at = -1;
  const lean = { x: 0, y: 0, toX: 0, toY: 0 };
  const calm = typeof matchMedia !== 'undefined' && matchMedia('(prefers-reduced-motion: reduce)').matches;
  const night = $derived(look.value === 'auto' ? dark : look.value === 'dark');

  type Hills = { count: number; all: (at: number) => number; both: (at: number) => number; alone: (at: number) => number; up: number; down: number };
  const hills = (from: Band[]): Hills => {
    const top = from.map((b) => b.you + b.with);
    return { count: from.length, all: smooth(top), both: smooth(from.map((b) => b.with)), alone: smooth(from.map((b) => b.alone)), up: Math.max(0, ...top), down: Math.max(0, ...from.map((b) => b.alone)) };
  };
  const front = $derived(near && width ? hills(bands(width)) : null);
  const shade = $derived(near && width && behind ? hills(behind(width)) : null);

  $effect(() => {
    const scheme = matchMedia('(prefers-color-scheme: dark)');
    const read = () => (dark = scheme.matches);
    const size = new ResizeObserver(() => { width = canvas.clientWidth; height = canvas.clientHeight; });
    const seen = new IntersectionObserver((entries) => {
      if (!entries.some((entry) => entry.isIntersecting)) return;
      seen.disconnect();
      near = true;
    }, { rootMargin: '200px' });
    // What lies over the hills takes the pointer, so it is followed on the box they share.
    const box = canvas.parentElement!;
    const follow = (event: PointerEvent) => {
      if (calm || event.pointerType === 'touch') return;
      const edge = canvas.getBoundingClientRect();
      lean.toX = Math.max(-1, Math.min(1, ((event.clientX - edge.left) / edge.width) * 2 - 1));
      lean.toY = Math.max(-1, Math.min(1, ((event.clientY - edge.top) / edge.height) * 2 - 1));
      schedule();
    };
    const leave = () => { lean.toX = lean.toY = 0; schedule(); };
    read();
    scheme.addEventListener('change', read);
    box.addEventListener('pointermove', follow);
    box.addEventListener('pointerleave', leave);
    size.observe(canvas);
    seen.observe(canvas);
    return () => {
      scheme.removeEventListener('change', read);
      box.removeEventListener('pointermove', follow);
      box.removeEventListener('pointerleave', leave);
      size.disconnect();
      seen.disconnect();
      cancelAnimationFrame(raf);
      raf = 0;
    };
  });
  $effect(() => {
    void front; void shade; void night; void mark; void height;
    schedule();
  });

  const schedule = () => { raf ||= requestAnimationFrame(draw); };

  function draw(now: number) {
    raf = 0;
    const pen = canvas?.getContext('2d');
    if (!pen || !width || !height || !front) return;
    const scale = Math.min(devicePixelRatio || 1, 2);
    if (canvas.width !== Math.round(width * scale) || canvas.height !== Math.round(height * scale)) {
      canvas.width = Math.round(width * scale);
      canvas.height = Math.round(height * scale);
    }
    const dt = Math.min(0.05, (now - last) / 1000);
    last = now;
    const ease = (speed: number) => (calm ? 1 : 1 - Math.exp(-dt * speed));
    lean.x += (lean.toX - lean.x) * ease(9);
    lean.y += (lean.toY - lean.y) * ease(9);
    if (mark !== null) at = at < 0 ? mark : at + (mark - at) * ease(16);
    else at = -1;
    born ||= now;
    const grown = calm ? 1 : Math.min(1, (now - born) / 800);

    pen.setTransform(scale, 0, 0, scale, 0, 0);
    pen.clearRect(0, 0, width, height);
    const small = height < 130;
    const pad = small ? 6 : 26;
    const up = whole ? 1 : front.up;
    const down = whole ? 1 : front.down;
    const unit = up + down ? (height - pad * 2) / (up + down) : 0;
    const line = up + down ? pad + up * unit : height / 2;
    /** The hills come up from left to right. */
    const rise = (x: number) => 1 - (1 - Math.max(0, Math.min(1, grown * 1.7 - (x / width) * 0.7))) ** 3;
    const shape = (of: Hills, kind: 'all' | 'both' | 'alone', dx = 0, dy = 0, tall = 1) => {
      const path = new Path2D();
      const way = kind === 'alone' ? 1 : -1;
      path.moveTo(-40 + dx, line + dy);
      for (let x = -40; x <= width + 40; x += 3) path.lineTo(x + dx, line + dy + way * of[kind]((x / width) * of.count) * unit * tall * rise(x));
      path.lineTo(width + 40 + dx, line + dy);
      path.closePath();
      return path;
    };
    const fade = (from: number, to: number, ...colours: string[]) => {
      const out = pen.createLinearGradient(0, from, 0, to);
      colours.forEach((colour, i) => out.addColorStop(i / (colours.length - 1), colour));
      return out;
    };
    const ink = night ? '#f3faf5' : '#0f2a22';

    pen.save();
    pen.beginPath();
    pen.roundRect(0, 0, width, height, small ? 10 : 18);
    pen.clip();
    if (!small) {
      // Far behind and out of focus. This moves the most.
      pen.save();
      pen.filter = `blur(${7 * scale}px)`;
      pen.globalAlpha = night ? 0.16 : 0.24;
      pen.fillStyle = '#ff7db4';
      pen.fill(shape(front, 'all', 16 + lean.x * -24, -8 + lean.y * -10, 1.12));
      pen.fillStyle = '#ffd93d';
      pen.fill(shape(front, 'alone', 12 + lean.x * -17, 8 + lean.y * -7, 1.12));
      pen.restore();
    }
    pen.fillStyle = ink;
    pen.globalAlpha = 0.14;
    pen.fillRect(0, line - 0.75, width, 1.5);
    if (shade) {
      pen.globalAlpha = 0.12;
      pen.fill(shape(shade, 'all'));
      pen.fill(shape(shade, 'alone'));
    }
    pen.globalAlpha = 1;

    const lay = (path: Path2D, fill: CanvasGradient, shadow: string, drop: number) => {
      pen.save();
      pen.shadowColor = shadow;
      pen.shadowBlur = (small ? 8 : 20) * scale;
      pen.shadowOffsetX = lean.x * -9 * scale;
      pen.shadowOffsetY = (drop + lean.y * -5) * scale;
      pen.fillStyle = fill;
      pen.fill(path);
      pen.restore();
    };
    /** The same shade as on the two of them: dots of a deeper colour, larger towards `to`. */
    const dotted = (path: Path2D, colour: string, from: number, to: number) => {
      const cell = small ? 5 : 7;
      const row = cell * 0.87;
      const dots = new Path2D();
      for (let r = Math.floor(Math.min(from, to) / row); r * row < Math.max(from, to); r++) {
        const y = (r + 0.5) * row;
        const size = Math.max(0, Math.min(1, (y - from) / (to - from))) ** 1.3 * cell * 0.36;
        if (size < 0.4) continue;
        for (let x = r % 2 ? cell : cell / 2; x < width; x += cell) { dots.moveTo(x + size, y); dots.arc(x, y, size, 0, Math.PI * 2); }
      }
      pen.save();
      pen.clip(path);
      pen.fillStyle = colour;
      pen.fill(dots);
      pen.restore();
    };
    const mine = shape(front, 'all');
    const ours = shape(front, 'both');
    const its = shape(front, 'alone');
    const top = line - up * unit;
    const low = line + down * unit;
    lay(its, fade(line, low + 1, '#ffd93d', '#ffe267'), night ? '#0006' : '#b9860038', small ? 3 : 8);
    dotted(its, '#f2b705', low - (low - line) * 0.25, line);
    lay(mine, fade(top - 1, line, '#ff94c1', '#ff7db4', '#ff7db4'), night ? '#0006' : '#c93f7d3d', small ? 2 : 4);
    dotted(mine, '#e8559a', top + (line - top) * 0.3, line);
    pen.save();
    pen.clip(mine);
    lay(ours, fade(top, line, '#ff8a52', '#ff6a2b'), '#8f1f4a66', -3);
    dotted(ours, '#e2501a', top + (line - top) * 0.35, line);
    if (!small) {
      // Light along the top, which slides with the pointer.
      const x = width * (0.5 + lean.x * 0.5);
      const glow = pen.createRadialGradient(x, top, 0, x, top, width * 0.4);
      glow.addColorStop(0, '#ffffff3d');
      glow.addColorStop(1, '#fff0');
      pen.fillStyle = glow;
      pen.fillRect(0, 0, width, line);
    }
    pen.restore();

    if (at >= 0) {
      const x = at * width;
      const y = line - front.all(at * front.count) * unit * rise(x);
      pen.strokeStyle = ink;
      pen.lineWidth = 2;
      pen.beginPath();
      pen.moveTo(x, y);
      pen.lineTo(x, line + front.alone(at * front.count) * unit * rise(x));
      pen.stroke();
      pen.fillStyle = night ? '#0c1f19' : '#fff9ec';
      pen.beginPath();
      pen.arc(x, y, small ? 4 : 5.5, 0, Math.PI * 2);
      pen.fill();
      pen.lineWidth = small ? 2.5 : 3;
      pen.stroke();
    }
    pen.restore();
    if (grown < 1 || Math.abs(lean.toX - lean.x) + Math.abs(lean.toY - lean.y) > 0.002 || (mark !== null && Math.abs(mark - at) > 0.0004)) schedule();
  }
</script>

<canvas class="bands" bind:this={canvas} aria-hidden="true"></canvas>
