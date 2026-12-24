// SPDX-License-Identifier: AGPL-3.0-only
// Drivetrain engine shared by the landing page and the kit.
// A chain is a path wrapped around cogs. One link is one pitch long, and a cog of n teeth
// has a pitch radius of n * pitch / 2π, so rollers always land in the gaps between teeth.
'use strict';

const TAU = Math.PI * 2;
const INK = '#131313', IVORY = '#f5f3de', GREEN = '#4ade80', PINE = '#0a5c43', MOSS = '#25362d';

const PALETTE = {
  green: { ground: GREEN, cog: PINE, hub: INK, outer: INK, inner: IVORY, pin: GREEN },
  ivory: { ground: IVORY, cog: GREEN, hub: INK, outer: INK, inner: PINE, pin: IVORY },
  ink: { ground: INK, cog: MOSS, hub: IVORY, outer: IVORY, inner: GREEN, pin: INK },
};

/* An invented week. Hours of the day; y = you alone, w = you with an agent, a = agent alone. */
const WEEK = [
  ['Monday', [[9.2, 10.4, 'w'], [10.4, 12, 'a'], [16, 17.4, 'y'], [19.5, 20.6, 'w']]],
  ['Tuesday', [[8.5, 9.3, 'y'], [15.5, 17.6, 'w'], [17.6, 18.4, 'a'], [21, 22, 'w']]],
  ['Wednesday', [[12.2, 13, 'w'], [13, 16.2, 'a'], [20, 21.3, 'w']]],
  ['Thursday', [[7.5, 8.4, 'y'], [16, 18.6, 'w'], [18.6, 19.6, 'a'], [20.2, 22.4, 'w']]],
  ['Friday', [[15.4, 16.2, 'w'], [16.2, 17, 'a'], [22, 23.5, 'w']]],
  ['Saturday', [[0, 1.4, 'w'], [1.4, 7.5, 'a'], [11, 13.4, 'w'], [14.6, 16, 'y'], [17, 19.2, 'w']]],
  ['Sunday', [[10.5, 12.6, 'y'], [14, 16.4, 'w'], [16.4, 17.5, 'a'], [18.6, 20, 'w']]],
];
const hm = minutes => {
  const m = Math.round(minutes);
  return `${Math.floor(m / 60)}h ${String(m % 60).padStart(2, '0')}m`;
};
const minutesOf = (day, kinds) => day[1].reduce((sum, [a, b, k]) => sum + (kinds.includes(k) ? (b - a) * 60 : 0), 0);

/* Tangent lines between consecutive cogs, then the arcs that join them. dir 1 is clockwise on screen. */
function chainPath(cogs) {
  const runs = [];
  for (let i = 1; i < cogs.length; i++) {
    const a = cogs[i - 1], b = cogs[i];
    const dx = b.x - a.x, dy = b.y - a.y;
    const k = a.r * a.dir - b.r * b.dir;
    const length = Math.sqrt(Math.max(1, dx * dx + dy * dy - k * k));
    const angle = Math.atan2(dy, dx) + Math.atan2(k, length);
    const ux = Math.cos(angle), uy = Math.sin(angle);
    runs.push({ ux, uy, length, x: a.x + a.r * a.dir * uy, y: a.y - a.r * a.dir * ux });
  }
  const segments = [];
  let s = 0;
  runs.forEach((run, i) => {
    segments.push({ kind: 'line', s, ...run });
    s += run.length;
    const cog = cogs[i + 1], next = runs[i + 1];
    if (!next) return;
    const into = Math.atan2(-cog.dir * run.ux, cog.dir * run.uy);
    const out = Math.atan2(-cog.dir * next.ux, cog.dir * next.uy);
    let sweep = (((out - into) * cog.dir) % TAU + TAU) % TAU;
    if (sweep > TAU - 1e-4) sweep = 0;
    cog.s = s; cog.a0 = into;
    segments.push({ kind: 'arc', s, length: sweep * cog.r, x: cog.x, y: cog.y, r: cog.r, a: into, dir: cog.dir });
    s += sweep * cog.r;
  });
  return { segments, length: s };
}

/* Pin positions for a chain that has travelled `pos` links. `shake` rattles the straight parts. */
function chainPins(path, pitch, pos, shake = 0, time = 0) {
  const whole = Math.floor(pos), pins = [];
  let at = 0;
  for (let k = -1; ; k++) {
    const s = (k + pos - whole) * pitch;
    if (s > path.length) break;
    while (at < path.segments.length - 1 && s > path.segments[at].s + path.segments[at].length) at++;
    const g = path.segments[at], d = s - g.s;
    let x, y;
    if (g.kind === 'line') {
      const wobble = shake && !g.still && g.length > pitch * 5
        ? Math.sin(Math.PI * Math.min(1, Math.max(0, d / g.length))) * Math.sin(time * 26 + at) * shake : 0;
      x = g.x + g.ux * d - g.uy * wobble; y = g.y + g.uy * d + g.ux * wobble;
    } else {
      const a = g.a + g.dir * d / g.r;
      x = g.x + g.r * Math.cos(a); y = g.y + g.r * Math.sin(a);
    }
    pins.push({ x, y, id: k - whole });
  }
  return pins;
}

function plates(ctx, pins, parity, pitch, top, bottom) {
  const R = pitch * (parity ? .3 : .37), waist = pitch * (parity ? .13 : .17), t = .9;
  const cx = R * Math.cos(t), cy = R * Math.sin(t);
  ctx.beginPath();
  for (let i = 1; i < pins.length; i++) {
    const a = pins[i - 1], b = pins[i];
    if ((a.id & 1) !== parity) continue;
    if (Math.max(a.y, b.y) < top - pitch || Math.min(a.y, b.y) > bottom + pitch) continue;
    const L = Math.hypot(b.x - a.x, b.y - a.y);
    ctx.save();
    ctx.translate(a.x, a.y);
    ctx.rotate(Math.atan2(b.y - a.y, b.x - a.x));
    ctx.moveTo(cx, cy);
    ctx.arc(0, 0, R, t, TAU - t);
    ctx.quadraticCurveTo(L / 2, -waist, L - cx, -cy);
    ctx.arc(L, 0, R, Math.PI + t, TAU + Math.PI - t);
    ctx.quadraticCurveTo(L / 2, waist, cx, cy);
    ctx.closePath();
    ctx.restore();
  }
}

/* Links and small cogs keep their shape and only move, so each is drawn once and stamped from then on. */
const stamps = new Map();
const forgetStamps = () => { stamps.forEach(s => s.close()); stamps.clear(); };
function stamp(key, width, height, paint) {
  let image = stamps.get(key);
  if (!image) {
    const dpr = Math.min(2, window.devicePixelRatio || 1);
    const sheet = new OffscreenCanvas(Math.ceil(width * dpr), Math.ceil(height * dpr)), box = [sheet.width / dpr, sheet.height / dpr];
    const ctx = sheet.getContext('2d');
    ctx.scale(dpr, dpr); ctx.translate(box[0] / 2, box[1] / 2);
    paint(ctx);
    image = Object.assign(sheet.transferToImageBitmap(), { box });
    stamps.set(key, image);
  }
  return image;
}
const stick = (ctx, image) => ctx.drawImage(image, -image.box[0] / 2, -image.box[1] / 2, ...image.box);
function drawShape(ctx, key, shape, color, size, angle) {
  ctx.save(); ctx.rotate(angle);
  const paint = c => { c.fillStyle = color; c.fill(shape, 'evenodd'); };
  // A big picture costs more to turn than its outline does to fill.
  if (size > 160) paint(ctx);
  else stick(ctx, stamp(key + color, size, size, paint));
  ctx.restore();
}

/* Solid links count. Hollow links don't. */
function drawChain(ctx, pins, pitch, pal, { hollow = false, top = -1e9, bottom = 1e9 } = {}) {
  for (const parity of [1, 0]) {
    const color = parity && !hollow ? pal.inner : pal.outer;
    const link = stamp(`link${parity}${hollow}${color}${pitch}`, pitch * 1.9, pitch, c => {
      plates(c, [{ x: -pitch / 2, y: 0, id: parity }, { x: pitch / 2, y: 0, id: parity + 1 }], parity, pitch, -1e9, 1e9);
      c.fillStyle = hollow ? pal.ground : color; c.fill();
      if (hollow) { c.strokeStyle = color; c.lineWidth = Math.max(1.4, pitch * .055); c.stroke(); }
    });
    for (let i = 1; i < pins.length; i++) {
      const a = pins[i - 1], b = pins[i];
      if ((a.id & 1) !== parity || Math.max(a.y, b.y) < top - pitch || Math.min(a.y, b.y) > bottom + pitch) continue;
      ctx.save();
      ctx.translate((a.x + b.x) / 2, (a.y + b.y) / 2); ctx.rotate(Math.atan2(b.y - a.y, b.x - a.x));
      stick(ctx, link);
      ctx.restore();
    }
  }
  ctx.beginPath();
  for (const { x, y } of pins) {
    if (y < top - pitch || y > bottom + pitch) continue;
    ctx.moveTo(x + pitch * .12, y); ctx.arc(x, y, pitch * .12, 0, TAU);
  }
  ctx.fillStyle = hollow ? pal.outer : pal.pin; ctx.fill();
}

function cogShape(n, pitch, holes = []) {
  const path = new Path2D(), r = n * pitch / TAU, step = TAU / n;
  const seat = pitch * .27, tip = r + pitch * .3;
  for (let i = 0; i < n; i++) {
    const a = i * step, before = a - step / 2;
    for (const e of [-.09, .09]) {
      const b = before + e * step;
      path[i || e > 0 ? 'lineTo' : 'moveTo'](tip * Math.cos(b), tip * Math.sin(b));
    }
    path.arc(r * Math.cos(a), r * Math.sin(a), seat, a - Math.PI / 2, a + Math.PI / 2, true);
  }
  path.closePath();
  for (const [x, y, hr] of holes) { path.moveTo(x + hr, y); path.arc(x, y, hr, 0, TAU); }
  return path;
}
const ringHoles = (r, count, at, size) => Array.from({ length: count }, (_, i) =>
  [r * at * Math.cos(i / count * TAU), r * at * Math.sin(i / count * TAU), r * size]);

/* Seven days as a seven-speed. The metal turns, the data stays put: midnight is at the top. */
function cassetteShapes(r, pitch) {
  const outer = r * .8, inner = r * .34, w = (outer - inner) / 7;
  return {
    r, w,
    drive: cogShape(Math.round(TAU * r / pitch), pitch, [[0, 0, r * .905]]),
    rings: WEEK.map((_, i) => {
      const R = inner + w * (i + .8), n = Math.round(TAU * R / Math.max(8, w * .5));
      return { mid: R - w * .4, disc: cogShape(n, TAU * R / n, [[0, 0, R - w * .8]]), size: R * 2 + w };
    }),
  };
}
function drawCassette(ctx, x, y, shapes, angle, selected, pal) {
  const { r, w } = shapes;
  ctx.save();
  ctx.translate(x, y);
  drawShape(ctx, 'drive' + r, shapes.drive, pal.cog, r * 2.3, angle);
  ctx.fillStyle = '#a9ab9b';
  ctx.textAlign = 'center'; ctx.textBaseline = 'middle';
  ctx.font = `500 ${Math.max(11, r * .043)}px Allo, sans-serif`;
  [['12am', 0, -1], ['6am', 1, 0], ['noon', 0, 1], ['6pm', -1, 0]].forEach(([label, dx, dy]) => {
    ctx.save(); ctx.translate(dx * r * .853, dy * r * .853); ctx.rotate(dx * Math.PI / 2);
    ctx.fillText(label, 0, 0); ctx.restore();
  });
  for (let i = 6; i >= 0; i--) {
    const { disc, size } = shapes.rings[i];
    drawShape(ctx, `ring${i} ${r}`, disc, i === selected ? '#31493c' : '#1f2b25', size, angle * (1 + (6 - i) * .12));
  }
  WEEK.forEach((day, i) => {
    const R = shapes.rings[i].mid, wide = w * .42, plate = i === selected ? '#31493c' : '#1f2b25';
    ctx.globalAlpha = i === selected ? 1 : .42;
    for (const [from, to, kind] of day[1]) {
      const a = from / 24 * TAU - TAU / 4, b = to / 24 * TAU - TAU / 4;
      ctx.beginPath(); ctx.arc(0, 0, R, a, b);
      ctx.lineWidth = wide; ctx.strokeStyle = kind === 'y' ? IVORY : GREEN; ctx.stroke();
      if (kind !== 'a') continue;
      const edge = Math.max(1.3, w * .06);
      ctx.beginPath(); ctx.arc(0, 0, R, a + edge / R, b - edge / R);
      ctx.lineWidth = wide - edge * 2; ctx.globalAlpha = 1; ctx.strokeStyle = plate; ctx.stroke();
      ctx.globalAlpha = i === selected ? 1 : .42;
    }
  });
  ctx.globalAlpha = 1;
    ctx.restore();
}

/* Canvas that matches its CSS box, at most 2x. */
function fitCanvas(canvas, width, height) {
  const dpr = Math.min(2, window.devicePixelRatio || 1);
  canvas.width = Math.round(width * dpr); canvas.height = Math.round(height * dpr);
  const ctx = canvas.getContext('2d');
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  return ctx;
}

const calm = matchMedia('(prefers-reduced-motion: reduce)');

/* A short straight chain where every link carries its own kind: y you, w both, a agent alone, d done, o open. */
function drawStrip(ctx, x, y, pitch, kinds, pal) {
  const pins = Array.from({ length: kinds.length + 1 }, (_, i) => ({ x: x + i * pitch, y, id: i }));
  const both = pal.ground === IVORY ? INK : GREEN;
  for (const parity of [1, 0]) {
    kinds.forEach((kind, i) => {
      if ((i & 1) !== parity) return;
      const color = kind === 'y' ? IVORY : both;
      plates(ctx, [pins[i], pins[i + 1]], parity, pitch, -1e9, 1e9);
      if (kind === 'a' || kind === 'o') {
        ctx.fillStyle = pal.ground; ctx.fill();
        ctx.lineWidth = Math.max(1.3, pitch * .07); ctx.strokeStyle = color; ctx.stroke();
      } else { ctx.fillStyle = color; ctx.fill(); }
    });
  }
  pins.forEach((p, i) => {
    const hollow = [kinds[i - 1], kinds[i]].every(k => !k || 'ao'.includes(k));
    ctx.fillStyle = hollow ? both : pal.ground;
    ctx.beginPath(); ctx.arc(p.x, p.y, pitch * .13, 0, TAU); ctx.fill();
  });
}
