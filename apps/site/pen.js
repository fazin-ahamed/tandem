// SPDX-License-Identifier: AGPL-3.0-only
/* A ballpoint pen in SVG: wobbly lines, loops, arrows and hatching from a seeded hand.
   Every stroke gets pathLength="1" so the page can draw it in once. */
module.exports = function pen(seed = 7) {
  let s = seed;
  const rnd = () => (s = (s * 16807) % 2147483647) / 2147483647;
  const J = a => (rnd() * 2 - 1) * a;
  const f = n => +n.toFixed(1);
  let order = 0;

  function curve(p) {
    let d = `M${f(p[0][0])} ${f(p[0][1])}`;
    for (let i = 0; i < p.length - 1; i++) {
      const a = p[i - 1] || p[i], b = p[i], c = p[i + 1], e = p[i + 2] || c;
      d += `C${f(b[0] + (c[0] - a[0]) / 6)} ${f(b[1] + (c[1] - a[1]) / 6)} ${f(c[0] - (e[0] - b[0]) / 6)} ${f(c[1] - (e[1] - b[1]) / 6)} ${f(c[0])} ${f(c[1])}`;
    }
    return d;
  }
  let hold = false;
  const stroke = (d, w = 2, extra = '') => `<path class="pen" pathLength="1" style="--o:${hold ? order : order++}" d="${d}" stroke-width="${w}" ${extra}/>`;

  function lineD(x1, y1, x2, y2, { bow = .03, j = .7, n } = {}) {
    const L = Math.hypot(x2 - x1, y2 - y1) || 1; n = n || Math.max(3, Math.round(L / 36));
    const nx = -(y2 - y1) / L, ny = (x2 - x1) / L, b = L * bow * (rnd() > .5 ? 1 : -1), p = [];
    for (let i = 0; i <= n; i++) { const t = i / n, k = Math.sin(Math.PI * t) * b; p.push([x1 + (x2 - x1) * t + nx * k + J(j), y1 + (y2 - y1) * t + ny * k + J(j)]); }
    return curve(p);
  }
  const line = (x1, y1, x2, y2, o = {}) => stroke(lineD(x1, y1, x2, y2, o), o.w || 2);

  // a loop drawn around something: never closes cleanly, runs a little past its start
  function loop(cx, cy, rx, ry, { over = .55, tilt = -.1, j = .05, w = 2 } = {}) {
    const p = [], a0 = -Math.PI * .7 + J(.3), N = 24;
    for (let i = 0; i <= N; i++) {
      const a = a0 + (Math.PI * 2 + over) * i / N, k = 1 + J(j) + (i / N) * .1;
      const x = Math.cos(a) * rx * k, y = Math.sin(a) * ry * k;
      p.push([cx + x * Math.cos(tilt) - y * Math.sin(tilt), cy + x * Math.sin(tilt) + y * Math.cos(tilt)]);
    }
    return stroke(curve(p), w);
  }

  function arrow(x1, y1, x2, y2, { bend = .25, w = 2, head = 11 } = {}) {
    const L = Math.hypot(x2 - x1, y2 - y1), nx = -(y2 - y1) / L, ny = (x2 - x1) / L;
    const c = [(x1 + x2) / 2 + nx * L * bend, (y1 + y2) / 2 + ny * L * bend], p = [];
    for (let i = 0; i <= 9; i++) { const t = i / 9, u = 1 - t; p.push([u * u * x1 + 2 * u * t * c[0] + t * t * x2 + J(.5), u * u * y1 + 2 * u * t * c[1] + t * t * y2 + J(.5)]); }
    p[9] = [x2, y2];
    const a = Math.atan2(y2 - p[8][1], x2 - p[8][0]);
    return stroke(curve(p), w) + [2.55, -2.6].map(t => stroke(lineD(x2, y2, x2 + Math.cos(a + t) * head, y2 + Math.sin(a + t) * head, { n: 2, j: .4, bow: .02 }), w)).join('');
  }

  // a rounded rectangle traced by hand, ending a touch past where it began
  function roundRect(x, y, w, h, r, { j = .9, sw = 2, over = .035 } = {}) {
    r = Math.min(r, h / 2, w / 2);
    const P = 2 * (w - 2 * r) + 2 * (h - 2 * r) + 2 * Math.PI * r, pts = [], N = Math.round(P / 9);
    const at = t => {
      let d = ((t % 1) + 1) % 1 * P;
      const seg = [[w - 2 * r, (u) => [x + r + u, y]], [Math.PI * r / 2, (u) => { const a = -Math.PI / 2 + u / r; return [x + w - r + Math.cos(a) * r, y + r + Math.sin(a) * r]; }],
        [h - 2 * r, (u) => [x + w, y + r + u]], [Math.PI * r / 2, (u) => { const a = u / r; return [x + w - r + Math.cos(a) * r, y + h - r + Math.sin(a) * r]; }],
        [w - 2 * r, (u) => [x + w - r - u, y + h]], [Math.PI * r / 2, (u) => { const a = Math.PI / 2 + u / r; return [x + r + Math.cos(a) * r, y + h - r + Math.sin(a) * r]; }],
        [h - 2 * r, (u) => [x, y + h - r - u]], [Math.PI * r / 2, (u) => { const a = Math.PI + u / r; return [x + r + Math.cos(a) * r, y + r + Math.sin(a) * r]; }]];
      for (const [len, fn] of seg) { if (d <= len) return fn(d); d -= len; }
      return [x + r, y];
    };
    const t0 = .02 + rnd() * .05;
    for (let i = 0; i <= N; i++) { const [px, py] = at(t0 + (1 + over) * i / N); pts.push([px + J(j), py + J(j)]); }
    return stroke(curve(pts), sw);
  }

  // hatching inside a clip path: quick parallel strokes, none perfectly straight
  function hatch(clipId, x, y, w, h, { gap = 6, w: sw = 1.6, colour = 'currentColor' } = {}) {
    let g = `<g clip-path="url(#${clipId})" stroke="${colour}">`;
    hold = true;
    for (let k = -h; k < w; k += gap + J(1)) g += line(x + k, y + h + 2, x + k + h, y - 2, { j: .5, bow: .01, n: 3, w: sw });
    hold = false; order++;
    return g + '</g>';
  }

  return { line, loop, arrow, roundRect, hatch, lineD, curve, rnd };
};
