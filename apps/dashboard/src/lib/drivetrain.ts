// SPDX-License-Identifier: AGPL-3.0-only
// The landing page's drivetrain, for the dashboard. A chain is a path wrapped around cogs. One link is one pitch long,
// and a cog of n teeth has a pitch radius of n * pitch / 2π, so rollers always land in the gaps between teeth.

export const TAU = Math.PI * 2;
export const INK = '#131313';
export const IVORY = '#f5f3de';
export const GREEN = '#4ade80';
export const PINE = '#0a5c43';
export const MOSS = '#25362d';

export type Cog = { x: number; y: number; r: number; dir: 1 | -1; s?: number; a0?: number };
type Line = { kind: 'line'; s: number; length: number; x: number; y: number; ux: number; uy: number };
type Arc = { kind: 'arc'; s: number; length: number; x: number; y: number; r: number; a: number; dir: number };
export type Path = { segments: (Line | Arc)[]; length: number };
export type Pin = { x: number; y: number; id: number };
export type Paint = { color: string; pin: string; hollow?: boolean };

/** Tangent lines between consecutive cogs, then the arcs that join them. dir 1 is clockwise on screen. */
export function chainPath(cogs: Cog[]): Path {
  const runs = cogs.slice(1).map((b, i) => {
    const a = cogs[i];
    const dx = b.x - a.x, dy = b.y - a.y;
    const k = a.r * a.dir - b.r * b.dir;
    const length = Math.sqrt(Math.max(1, dx * dx + dy * dy - k * k));
    const angle = Math.atan2(dy, dx) + Math.atan2(k, length);
    const ux = Math.cos(angle), uy = Math.sin(angle);
    return { ux, uy, length, x: a.x + a.r * a.dir * uy, y: a.y - a.r * a.dir * ux };
  });
  const segments: Path['segments'] = [];
  let s = 0;
  runs.forEach((run, i) => {
    segments.push({ kind: 'line', s, ...run });
    s += run.length;
    const cog = cogs[i + 1], next = runs[i + 1];
    if (!next) return;
    const into = Math.atan2(-cog.dir * run.ux, cog.dir * run.uy);
    const out = Math.atan2(-cog.dir * next.ux, cog.dir * next.uy);
    let sweep = ((((out - into) * cog.dir) % TAU) + TAU) % TAU;
    if (sweep > TAU - 1e-4) sweep = 0;
    cog.s = s;
    cog.a0 = into;
    segments.push({ kind: 'arc', s, length: sweep * cog.r, x: cog.x, y: cog.y, r: cog.r, a: into, dir: cog.dir });
    s += sweep * cog.r;
  });
  return { segments, length: s };
}

/** Pin positions for a chain that has travelled `pos` links. */
export function chainPins(path: Path, pitch: number, pos: number): Pin[] {
  const whole = Math.floor(pos), pins: Pin[] = [];
  let at = 0;
  for (let k = -1; ; k++) {
    const s = (k + pos - whole) * pitch;
    if (s > path.length) break;
    while (at < path.segments.length - 1 && s > path.segments[at].s + path.segments[at].length) at++;
    const g = path.segments[at], d = s - g.s;
    if (g.kind === 'line') pins.push({ x: g.x + g.ux * d, y: g.y + g.uy * d, id: k - whole });
    else pins.push({ x: g.x + g.r * Math.cos(g.a + (g.dir * d) / g.r), y: g.y + g.r * Math.sin(g.a + (g.dir * d) / g.r), id: k - whole });
  }
  return pins;
}

/** How far a cog has turned once its chain has travelled `pos` links. */
export const turnOf = (cog: Cog, pitch: number, pos: number) => (cog.a0 ?? 0) + (cog.dir * (pos * pitch - (cog.s ?? 0))) / cog.r;

// A link's round ends and waist. Outer and inner plates alternate, as on a real chain.
const T = 0.9;
const plateOf = (pitch: number, parity: number) => ({ R: pitch * (parity ? 0.3 : 0.37), waist: pitch * (parity ? 0.13 : 0.17) });

export function drawChain(ctx: CanvasRenderingContext2D, pins: Pin[], pitch: number, paint: Paint) {
  for (const parity of [1, 0]) {
    const { R, waist } = plateOf(pitch, parity), cx = R * Math.cos(T), cy = R * Math.sin(T);
    ctx.beginPath();
    for (let i = 1; i < pins.length; i++) {
      const a = pins[i - 1], b = pins[i];
      if ((a.id & 1) !== parity) continue;
      const L = Math.hypot(b.x - a.x, b.y - a.y);
      ctx.save();
      ctx.translate(a.x, a.y);
      ctx.rotate(Math.atan2(b.y - a.y, b.x - a.x));
      ctx.moveTo(cx, cy);
      ctx.arc(0, 0, R, T, TAU - T);
      ctx.quadraticCurveTo(L / 2, -waist, L - cx, -cy);
      ctx.arc(L, 0, R, Math.PI + T, TAU + Math.PI - T);
      ctx.quadraticCurveTo(L / 2, waist, cx, cy);
      ctx.closePath();
      ctx.restore();
    }
    ctx.fillStyle = paint.hollow ? paint.pin : paint.color;
    ctx.fill();
    if (paint.hollow) {
      ctx.strokeStyle = paint.color;
      ctx.lineWidth = Math.max(1.4, pitch * 0.06);
      ctx.stroke();
    }
  }
  ctx.beginPath();
  for (const { x, y } of pins) {
    ctx.moveTo(x + pitch * 0.12, y);
    ctx.arc(x, y, pitch * 0.12, 0, TAU);
  }
  ctx.fillStyle = paint.hollow ? paint.color : paint.pin;
  ctx.fill();
}

/** A ring of n teeth, with a round hole unless `hole` is 0. Fill it with the even-odd rule. */
export function cogShape(n: number, pitch: number, hole: number): Path2D {
  const path = new Path2D(), r = (n * pitch) / TAU, step = TAU / n;
  const seat = pitch * 0.27, tip = r + pitch * 0.3;
  for (let i = 0; i < n; i++) {
    const a = i * step, before = a - step / 2;
    for (const e of [-0.09, 0.09]) {
      const b = before + e * step;
      path[i || e > 0 ? 'lineTo' : 'moveTo'](tip * Math.cos(b), tip * Math.sin(b));
    }
    path.arc(r * Math.cos(a), r * Math.sin(a), seat, a - Math.PI / 2, a + Math.PI / 2, true);
  }
  path.closePath();
  if (hole) {
    path.moveTo(hole, 0);
    path.arc(0, 0, hole, 0, TAU);
  }
  return path;
}

export type Ride = { start: number; end: number; kind: 'you' | 'with_agent' | 'agent_alone' };

const RING = '#1f2b25';
const RING_ON = '#31493c';

/** The cogs of a seven-speed week. Each ring is cut once and scaled to the width it has that moment. */
export function weekShapes(r: number, pitch: number) {
  const inner = r * 0.36, band = r * 0.44;
  return {
    drive: cogShape(Math.round((TAU * r) / pitch), pitch, r * 0.905),
    inner,
    band,
    rings: Array.from({ length: 7 }, (_, i) => {
      const at = inner + (band * (i + 1)) / 7, n = Math.round((TAU * at) / 10);
      return { at, disc: cogShape(n, (TAU * at) / n, 0) };
    }),
  };
}
export type WeekShapes = ReturnType<typeof weekShapes>;

/** Where each ring ends and how wide it is. `open` runs from 0, a thin ring, to 1, the picked day. */
export function weekRings({ inner, band }: WeekShapes, open: number[]) {
  const weight = open.map((o) => 1 + 1.7 * o), unit = band / weight.reduce((a, b) => a + b, 0);
  let edge = inner;
  return weight.map((w) => ({ width: w * unit, edge: (edge += w * unit) }));
}

/** Seven days, each once around a clock with midnight at the top. The picked day is wide and bright. The metal turns,
 *  the rides stay put. Rides and `now` are fractions of their day. */
export function drawWeek(ctx: CanvasRenderingContext2D, r: number, shapes: WeekShapes, angle: number, days: Ride[][], open: number[], labels: string[], now: { day: number; at: number } | null) {
  ctx.save();
  ctx.rotate(angle);
  ctx.fillStyle = MOSS;
  ctx.fill(shapes.drive, 'evenodd');
  ctx.restore();
  ctx.fillStyle = '#a9ab9b';
  ctx.textAlign = 'center';
  ctx.textBaseline = 'middle';
  ctx.font = `500 ${Math.max(11, r * 0.046)}px Allo, sans-serif`;
  labels.forEach((label, i) => {
    ctx.save();
    ctx.rotate((i * TAU) / 4);
    ctx.translate(0, -r * 0.856);
    if (i === 2) ctx.rotate(Math.PI);
    ctx.fillText(label, 0, 0);
    ctx.restore();
  });
  const rings = weekRings(shapes, open);
  for (let i = 6; i >= 0; i--) {
    const { edge, width } = rings[i], size = (edge - 3) / shapes.rings[i].at;
    ctx.save();
    ctx.rotate(angle * (1 + (6 - i) * 0.12));
    ctx.scale(size, size);
    ctx.fillStyle = open[i] > 0.5 ? RING_ON : RING;
    ctx.fill(shapes.rings[i].disc, 'evenodd');
    ctx.restore();
    ctx.fillStyle = INK;
    ctx.beginPath();
    ctx.arc(0, 0, edge - width + 1, 0, TAU);
    ctx.fill();
  }
  const at = (part: number) => part * TAU - TAU / 4;
  days.forEach((rides, i) => {
    const { edge, width } = rings[i], R = edge - width / 2 - 1, wide = width * (0.44 + 0.12 * open[i]);
    const line = Math.max(1.3, width * 0.05), alpha = 0.45 + 0.55 * open[i];
    const arc = (a: number, b: number, w: number, color: string) => {
      ctx.beginPath();
      ctx.arc(0, 0, R, a, b);
      ctx.lineWidth = w;
      ctx.strokeStyle = color;
      ctx.stroke();
    };
    for (const { start, end, kind } of rides) {
      // A short ride still gets a mark wide enough to see.
      const a = at(start), b = Math.max(a + 3 / R, at(end));
      ctx.globalAlpha = alpha;
      arc(a, b, wide, kind === 'you' ? IVORY : GREEN);
      ctx.globalAlpha = 1;
      if (kind === 'agent_alone' && (b - a) * R > line * 3) arc(a + line / R, b - line / R, wide - line * 2, open[i] > 0.5 ? RING_ON : RING);
    }
    if (now?.day === i) arc(at(now.at) - 1.25 / R, at(now.at) + 1.25 / R, width * 0.86, IVORY);
  });
}

export type Riders = 'both' | 'you' | 'agent' | 'none';

/** The landing page's bike, standing on y with its middle at x. You are in front. */
export function drawBike(ctx: CanvasRenderingContext2D, x: number, y: number, u: number, turn: number, wheels: number, riding: Riders, dark: boolean) {
  const P = (px: number, py: number): [number, number] => [x + px * u, y + py * u];
  // On a dark ground the ink parts would vanish, so they are drawn in the ground's own light metal.
  const metal = dark ? '#a9ab9b' : INK, frame = dark ? '#12805e' : PINE, robot = dark ? GREEN : INK, eyes = dark ? INK : GREEN;
  type Point = [number, number];
  const line = (color: string, width: number, ...points: Point[]) => {
    ctx.strokeStyle = color;
    ctx.lineWidth = width * u;
    ctx.lineCap = ctx.lineJoin = 'round';
    ctx.beginPath();
    points.forEach((p, i) => ctx[i ? 'lineTo' : 'moveTo'](...P(...p)));
    ctx.stroke();
  };
  for (const wx of [-2.45, 2.45]) {
    const [cx, cy] = P(wx, -1);
    ctx.strokeStyle = metal;
    ctx.lineWidth = 0.17 * u;
    ctx.beginPath();
    ctx.arc(cx, cy, 0.92 * u, 0, TAU);
    ctx.stroke();
    ctx.lineWidth = 0.035 * u;
    ctx.beginPath();
    for (let i = 0; i < 12; i++) {
      const a = wheels + (i / 12) * TAU;
      ctx.moveTo(cx, cy);
      ctx.lineTo(cx + 0.85 * u * Math.cos(a), cy + 0.85 * u * Math.sin(a));
    }
    ctx.stroke();
  }
  const riders = [
    { bb: [-0.85, -0.9] as Point, seat: [-1.35, -2.5] as Point, hand: [0.28, -2.95] as Point, turn, coat: robot, far: dark ? '#2b9457' : '#0b3d2a', agent: true, on: riding === 'both' || riding === 'agent' },
    { bb: [0.8, -0.9] as Point, seat: [0.3, -2.5] as Point, hand: [1.95, -2.95] as Point, turn: turn * 0.98 + 0.4, coat: IVORY, far: '#c9c7ab', agent: false, on: riding === 'both' || riding === 'you' },
  ];
  const leg = (r: (typeof riders)[number], extra: number, color: string) => {
    const hip: Point = [r.seat[0] + 0.02, r.seat[1] - 0.22];
    const foot: Point = [r.bb[0] + 0.42 * Math.cos(r.turn + extra), r.bb[1] + 0.42 * Math.sin(r.turn + extra)];
    const dx = foot[0] - hip[0], dy = foot[1] - hip[1], d = Math.min(2.18, Math.hypot(dx, dy));
    const bend = Math.atan2(dy, dx) - Math.acos(d / 2 / 1.1);
    line(color, 0.3, hip, [hip[0] + 1.1 * Math.cos(bend), hip[1] + 1.1 * Math.sin(bend)], foot);
    line(color, 0.2, [foot[0] - 0.12, foot[1] + 0.06], [foot[0] + 0.24, foot[1] + 0.06]);
  };
  for (const r of riders) if (r.on) leg(r, Math.PI, r.far);
  const rear: Point = [-2.45, -1], front: Point = [2.45, -1], [r1, r2] = riders;
  line(frame, 0.15, rear, r1.bb, r2.bb, [2.02, -2.05]);
  line(frame, 0.15, rear, [-1.28, -2.2], r1.bb);
  line(frame, 0.15, [-1.28, -2.2], [0.38, -2.2], [1.98, -2.2]);
  line(frame, 0.15, r2.bb, [0.38, -2.2]);
  line(frame, 0.15, r1.bb, [0.36, -2.15]);
  line(frame, 0.15, [1.9, -2.6], front);
  line(metal, 0.13, [0.42, -2.3], [0.18, -2.9], [0.42, -2.98]);
  line(metal, 0.13, [1.92, -2.6], [1.86, -2.9], [2.12, -2.98]);
  for (const r of riders) {
    line(metal, 0.2, [r.seat[0] - 0.28, r.seat[1]], [r.seat[0] + 0.3, r.seat[1]]);
    line(metal, 0.13, [r.seat[0] + 0.06, r.seat[1] + 0.3], r.seat);
    if (!r.on) continue;
    leg(r, 0, r.coat);
    const hip: Point = [r.seat[0] + 0.02, r.seat[1] - 0.22], chest: Point = [hip[0] + 0.62, hip[1] - 1.1];
    line(r.coat, 0.56, hip, chest);
    line(r.coat, 0.24, [chest[0] + 0.04, chest[1] + 0.1], [chest[0] + 0.5, chest[1] + 0.72], r.hand);
    const [hx, hy] = P(chest[0] + 0.3, chest[1] - 0.72);
    ctx.fillStyle = r.coat;
    ctx.beginPath();
    if (r.agent) {
      ctx.roundRect(hx - 0.5 * u, hy - 0.4 * u, u, 0.8 * u, 0.26 * u);
      ctx.fill();
      ctx.fillStyle = eyes;
      ctx.beginPath();
      ctx.arc(hx + 0.04 * u, hy, 0.11 * u, 0, TAU);
      ctx.arc(hx + 0.32 * u, hy, 0.11 * u, 0, TAU);
      ctx.fill();
    } else {
      const cap = dark ? PINE : INK;
      ctx.arc(hx, hy, 0.43 * u, 0, TAU);
      ctx.fill();
      ctx.fillStyle = cap;
      ctx.beginPath();
      ctx.arc(hx, hy - 0.06 * u, 0.47 * u, Math.PI, TAU);
      ctx.fill();
      ctx.beginPath();
      ctx.roundRect(hx + 0.1 * u, hy - 0.16 * u, 0.56 * u, 0.12 * u, 0.06 * u);
      ctx.fill();
      ctx.fillStyle = INK;
      ctx.beginPath();
      ctx.arc(hx + 0.24 * u, hy + 0.1 * u, 0.055 * u, 0, TAU);
      ctx.fill();
    }
  }
}

/** A canvas that matches its CSS box, at most 2x. */
export function fitCanvas(canvas: HTMLCanvasElement, width: number, height: number): CanvasRenderingContext2D | null {
  const dpr = Math.min(2, window.devicePixelRatio || 1);
  canvas.width = Math.round(width * dpr);
  canvas.height = Math.round(height * dpr);
  const ctx = canvas.getContext('2d');
  ctx?.setTransform(dpr, 0, 0, dpr, 0, 0);
  return ctx;
}
