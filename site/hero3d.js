// SPDX-License-Identifier: AGPL-3.0-only
// The hero mark as a ray-marched 3D object. The upper lane is you, the lower one your agent, and the lower
// one follows. It takes the shape of the kind of minute chosen on the hero's card. A solid lane counts, a
// hollow one doesn't. Without WebGL, or if anything here fails, the flat SVG mark stays.

const VERT = 'attribute vec2 p; void main() { gl_Position = vec4(p, 0.0, 1.0); }';
const FRAG = `
precision highp float;
uniform vec2 uRes, uCentre;
uniform float uScale, uBlend;
uniform mat3 uRot;
uniform vec4 uA, uB;            // lane centre x, y, half width, inner corner radius
uniform vec2 uHoleA, uHoleB, uDepth, uHollow;
uniform vec4 uKnob[3];          // position, radius
uniform vec2 uSpin[3];

float box(vec2 p, vec2 half_, vec4 r) {   // r: right-bottom, right-top, left-bottom, left-top
  r.xy = p.x > 0.0 ? r.xy : r.zw;
  float c = p.y > 0.0 ? r.x : r.y;
  vec2 q = abs(p) - half_ + c;
  return min(max(q.x, q.y), 0.0) + length(max(q, 0.0)) - c;
}
float join(float a, float b, float r) {   // a union with a round neck of radius r
  vec2 u = max(vec2(r - a, r - b), 0.0);
  return max(r, min(a, b)) - length(u);
}
float slab(float d, float z, float h, float bevel) {
  vec2 w = vec2(d + bevel, abs(z) - h + bevel);
  return min(max(w.x, w.y), 0.0) + length(max(w, 0.0)) - bevel;
}
float body(vec3 p) {
  float a = box(p.xy - uA.xy, vec2(uA.z, 5.5), vec4(5.5, 5.5, uA.w, 5.5));
  float b = box(p.xy - uB.xy, vec2(uB.z, 5.5), vec4(5.5, uB.w, 5.5, 5.5));
  // a hollow lane keeps only a rim; the amount morphs, so a lane opens from its middle
  float d = join(mix(a, abs(a + 0.62) - 0.62, uHollow.x), mix(b, abs(b + 0.62) - 0.62, uHollow.y), uBlend);
  d = max(d, 2.3 - length(p.xy - uHoleA));
  d = max(d, 2.3 - length(p.xy - uHoleB));
  // each point takes the depth of the nearer lane, so the neck twists as the lanes pass each other
  float near = smoothstep(-4.5, 4.5, b - a);
  float depth = mix(uDepth.y, uDepth.x, near), open = mix(uHollow.y, uHollow.x, near);
  return slab(d, p.z - depth, mix(2.5, 1.3, open), mix(0.72, 0.5, open)) * 0.6;
}
float knob(vec3 p, vec4 k, vec2 spin) {
  vec3 q = p - k.xyz;
  float c = cos(spin.x), s = sin(spin.x);
  q.yz = mat2(c, s, -s, c) * q.yz;
  c = cos(spin.y); s = sin(spin.y);
  q.xz = mat2(c, s, -s, c) * q.xz;
  return slab(length(q.xy) - k.w, q.z, k.w * 0.46, k.w * 0.24);
}
vec2 map(vec3 p) {              // distance, material
  vec2 hit = vec2(body(p), 0.0);
  hit.x = min(hit.x, min(knob(p, uKnob[0], uSpin[0]), knob(p, uKnob[1], uSpin[1])));
  float sun = knob(p, uKnob[2], uSpin[2]);
  return sun < hit.x ? vec2(sun, 1.0) : hit;
}
void main() {
  vec2 uv = (vec2(gl_FragCoord.x, uRes.y - gl_FragCoord.y) - uCentre) / uScale;
  if (dot(uv, uv) > 625.0) { gl_FragColor = vec4(0.0); return; }
  vec3 eye = vec3(0.0, 0.0, -70.0);
  vec3 ray = normalize(vec3(uv, 0.0) - eye);
  vec3 ro = uRot * eye + vec3(12.0, 12.0, 0.0);
  vec3 rd = uRot * ray;
  float t = 45.0, nearest = 1e5, at = t, material = 0.0;
  bool solid = false;
  for (int i = 0; i < 112; i++) {
    vec2 h = map(ro + rd * t);
    if (h.x < nearest) { nearest = h.x; at = t; material = h.y; }
    if (h.x < 0.01) { solid = true; break; }
    t += h.x;
    if (t > 98.0) break;
  }
  float alpha = solid ? 1.0 : clamp(1.0 - nearest * uScale / 1.1, 0.0, 1.0);
  if (alpha <= 0.0) { gl_FragColor = vec4(0.0); return; }
  vec3 p = ro + rd * at;
  const vec2 e = vec2(0.04, -0.04);
  vec3 n = normalize(e.xyy * map(p + e.xyy).x + e.yyx * map(p + e.yyx).x +
                     e.yxy * map(p + e.yxy).x + e.xxx * map(p + e.xxx).x);
  vec3 nv = n * uRot;           // back to the viewer's frame, so the lights stay put
  vec3 light = normalize(vec3(-0.42, -0.68, -0.62));
  float lit = smoothstep(-0.12, 0.64, dot(nv, light));
  float open = clamp(map(p + n * 1.3).x / 0.8, 0.0, 1.0);
  float gloss = pow(max(dot(reflect(ray, nv), light), 0.0), 24.0);
  float rim = pow(1.0 - min(abs(dot(nv, ray)), 1.0), 3.0);
  vec3 colour = mix(vec3(0.43, 0.55, 0.94), vec3(1.0), lit) * mix(0.84, 1.0, open);
  colour = mix(colour, vec3(0.66, 0.76, 1.0), rim * 0.45) + gloss * 0.16;
  if (material > 0.5) colour = mix(vec3(0.88, 0.55, 0.1), vec3(1.0, 0.8, 0.27), lit) * mix(0.86, 1.0, open) + gloss * 0.35;
  gl_FragColor = vec4(min(colour, 1.0) * alpha, alpha);
}`;

// One pose per kind of minute. a/b = lane centre x, y, half width, inner corner. Holes are offsets from their
// lane's centre. hollow = [you, agent]. sun = where the yellow agent puck sits (from the middle) and its size.
export const POSES = {
  tandem: { a: [16, 7.5, 7, 0.01], b: [8, 16.5, 7, 0.01], ha: 1.5, hb: -1.5, za: 0, zb: 0, blend: 1,
    hollow: [0, 0], yaw: -0.42, sun: [-11.4, 4.2, -3.4, 2.1] },
  you: { a: [14.4, 6.2, 7.8, 5.5], b: [3.4, 16.6, 5.8, 5.5], ha: 3.2, hb: -2.2, za: -1, zb: 3.4, blend: 1.4,
    hollow: [0, 1], yaw: -0.28, sun: [-12.6, 3.5, 0, 0.9] },
  agent: { a: [21.4, 3.8, 5.8, 5.5], b: [10.6, 15.4, 7.8, 5.5], ha: 2.2, hb: -3.2, za: 3.4, zb: -1.2, blend: 1.4,
    hollow: [1, 1], yaw: -0.6, sun: [-10.6, 4.6, -4, 2.8] },
  idle: { a: [24, 4.5, 5.5, 5.5], b: [0, 17.6, 5.5, 5.5], ha: 0, hb: 0, za: -1.6, zb: 1.6, blend: 3,
    hollow: [1, 1], yaw: -0.42, sun: [-12.6, 4.5, 1, 0.7] },
};
const FOLLOWS = new Set(['b', 'hb', 'zb']);   // the agent lane trails yours, the way a tandem's rear rider does
const KNOBS = [[-8.4, -10.4, -3, 2], [0.2, -12, -3, 1.45]];
// stacked layouts keep the white pucks beside the mark, clear of the text above it
const KNOBS_STACKED = [[-14, -3.5, -3, 1.9], [-9.5, -7, -3, 1.3]];

const copy = pose => Object.fromEntries(Object.entries(pose).map(([key, value]) => [key, Array.isArray(value) ? [...value] : value]));
const toward = (from, to, w) => Array.isArray(from) ? from.map((v, i) => v + (to[i] - v) * w) : from + (to - from) * w;

// Moves a pose part of the way to its target and returns how far it still has to go.
export function approach(now, target, seconds) {
  const lead = 1 - Math.exp(-seconds * 10), follow = 1 - Math.exp(-seconds * 6.5);
  let left = 0;
  for (const key of Object.keys(target)) {
    // hollowness: [yours, agent's] each follow their own lane
    now[key] = key === 'hollow'
      ? [toward(now[key][0], target[key][0], lead), toward(now[key][1], target[key][1], follow)]
      : toward(now[key], target[key], FOLLOWS.has(key) ? follow : lead);
    const gaps = [].concat(now[key]).map((v, i) => Math.abs(v - [].concat(target[key])[i]));
    left = Math.max(left, ...gaps);
  }
  return left;
}

function start(hero) {
  const mark = hero.querySelector('.giant');
  const reduced = matchMedia('(prefers-reduced-motion: reduce)');
  const canvas = document.createElement('canvas');
  canvas.className = 'giant-gl';
  canvas.setAttribute('aria-hidden', 'true');
  const gl = canvas.getContext('webgl', { alpha: true, antialias: false, premultipliedAlpha: true });
  if (!gl) return false;
  const program = gl.createProgram();
  for (const [type, source] of [[gl.VERTEX_SHADER, VERT], [gl.FRAGMENT_SHADER, FRAG]]) {
    const shader = gl.createShader(type);
    gl.shaderSource(shader, source);
    gl.compileShader(shader);
    if (!gl.getShaderParameter(shader, gl.COMPILE_STATUS)) {
      console.warn('hero3d:', gl.getShaderInfoLog(shader));
      return false;
    }
    gl.attachShader(program, shader);
  }
  gl.linkProgram(program);
  if (!gl.getProgramParameter(program, gl.LINK_STATUS)) return false;
  gl.useProgram(program);
  gl.bindBuffer(gl.ARRAY_BUFFER, gl.createBuffer());
  gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 3, -1, -1, 3]), gl.STATIC_DRAW);
  gl.enableVertexAttribArray(0);
  gl.vertexAttribPointer(0, 2, gl.FLOAT, false, 0, 0);
  const u = Object.fromEntries(['uRes', 'uCentre', 'uScale', 'uBlend', 'uRot', 'uA', 'uB', 'uHoleA', 'uHoleB', 'uDepth', 'uHollow', 'uKnob', 'uSpin']
    .map(name => [name, gl.getUniformLocation(program, name)]));
  hero.prepend(canvas);

  let quality = 1, scale = 1, centre = [0, 0], unit = 1;
  const stacked = matchMedia('(max-width: 1023px)');
  let target = POSES[hero.dataset.session] || POSES.tandem;
  // it arrives from two separate lanes, once
  const now = copy(reduced.matches ? target : POSES.idle);
  let arrive = reduced.matches ? 1 : 0, left = 1, phase = 0, last = 0, frame = 0, slow = 0, samples = 0;
  let visible = true;
  const aim = [0, 0], look = [0, 0];

  // The flat mark's box is the single source of truth for size and place, so CSS keeps control of layout.
  function measure() {
    const outer = canvas.getBoundingClientRect(), inner = mark.getBoundingClientRect();
    const wanted = Math.min(devicePixelRatio || 1, 1.5);
    scale = Math.min(wanted, Math.sqrt(1_800_000 / (outer.width * outer.height))) * quality;
    canvas.width = Math.round(outer.width * scale);
    canvas.height = Math.round(outer.height * scale);
    centre = [(inner.left - outer.left + inner.width / 2) * scale, (inner.top - outer.top + inner.height / 2) * scale];
    unit = inner.width / 24 * scale;
    gl.viewport(0, 0, canvas.width, canvas.height);
  }

  function draw() {
    // pedalling: while the shape is changing the lanes pump along the mark's own axis, half a turn apart
    const effort = Math.min(1, left / 5) * 0.55;
    const push = Math.sin(phase) * effort, trail = Math.sin(phase - 1.9) * effort;
    const a = [now.a[0] + push * 0.77, now.a[1] - push * 0.63, now.a[2], now.a[3]];
    const b = [now.b[0] - trail * 0.77, now.b[1] + trail * 0.63, now.b[2], now.b[3]];
    const yaw = now.yaw + look[0] * 0.6;
    const pitch = 0.24 - look[1] * 0.36;
    const cy = Math.cos(yaw), sy = Math.sin(yaw), cx = Math.cos(pitch), sx = Math.sin(pitch);
    const spread = 1 + (1 - arrive) * 0.8;
    const knobs = (stacked.matches ? KNOBS_STACKED : KNOBS)
      .flatMap(([x, y, z, r]) => [12 + x * spread, 12 + y * spread, z, r * arrive]);
    knobs.push(12 + now.sun[0] + push, 12 + now.sun[1] + push, now.sun[2], now.sun[3] * arrive);
    const spins = [0, 1, 2].flatMap(i => [0.75 + Math.sin(phase * 0.12 - i) * 0.4 - look[1],
      -0.35 + Math.sin(phase * 0.1 - i * 0.7) * 0.6 + look[0]]);

    gl.uniform2f(u.uRes, canvas.width, canvas.height);
    gl.uniform2f(u.uCentre, centre[0], centre[1]);
    gl.uniform1f(u.uScale, unit);
    gl.uniform1f(u.uBlend, now.blend);
    gl.uniformMatrix3fv(u.uRot, false, [cy, 0, -sy, sy * sx, cx, cy * sx, sy * cx, -sx, cy * cx]);
    gl.uniform4fv(u.uA, a);
    gl.uniform4fv(u.uB, b);
    gl.uniform2f(u.uHoleA, a[0] + now.ha, a[1]);
    gl.uniform2f(u.uHoleB, b[0] + now.hb, b[1]);
    gl.uniform2f(u.uDepth, now.za, now.zb);
    gl.uniform2f(u.uHollow, now.hollow[0], now.hollow[1]);
    gl.uniform4fv(u.uKnob, knobs);
    gl.uniform2fv(u.uSpin, spins);
    gl.drawArrays(gl.TRIANGLES, 0, 3);
    hero.style.setProperty('--look-x', look[0].toFixed(3));
    hero.style.setProperty('--look-y', look[1].toFixed(3));
  }

  // Frames are drawn only while something is changing, so a resting hero costs nothing.
  function tick(stamp) {
    frame = 0;
    const step = last ? Math.min(stamp - last, 50) : 16;
    last = stamp;
    left = approach(now, target, step / 1000);
    phase += step / 1000 * 11;
    arrive = Math.min(1, arrive + step / 900);
    look[0] += (aim[0] - look[0]) * 0.09;
    look[1] += (aim[1] - look[1]) * 0.09;
    draw();
    // a slow GPU drops resolution instead of frames
    slow += step;
    if (++samples === 40) {
      if (slow / samples > 28 && quality > 0.5) { quality *= 0.8; measure(); }
      slow = samples = 0;
    }
    if (left > 0.03 || arrive < 1 || Math.hypot(aim[0] - look[0], aim[1] - look[1]) > 0.003) wake();
    else last = 0;
  }
  function wake() {
    if (!frame && visible) frame = requestAnimationFrame(tick);
  }
  function settle() {
    cancelAnimationFrame(frame);
    frame = last = 0;
    Object.assign(now, copy(target));
    arrive = 1;
    left = 0;
    draw();
  }

  measure();
  draw();
  hero.classList.add('has-3d');
  new ResizeObserver(() => { measure(); draw(); }).observe(hero);
  new IntersectionObserver(([entry]) => {
    visible = entry.isIntersecting;
    if (visible) wake();
    else { cancelAnimationFrame(frame); frame = last = 0; }
  }).observe(hero);
  hero.addEventListener('session', event => {
    target = POSES[event.detail];
    if (reduced.matches) settle();
    else wake();
  });
  hero.addEventListener('pointermove', event => {
    if (event.pointerType !== 'mouse' || reduced.matches) return;
    aim[0] = event.clientX / innerWidth - 0.5;
    aim[1] = event.clientY / innerHeight - 0.5;
    wake();
  });
  hero.addEventListener('pointerleave', () => { aim[0] = aim[1] = 0; if (!reduced.matches) wake(); });
  reduced.addEventListener('change', () => { if (reduced.matches) settle(); });
  canvas.addEventListener('webglcontextlost', () => {
    cancelAnimationFrame(frame);
    visible = false;
    canvas.remove();
    hero.classList.remove('has-3d');
    document.documentElement.classList.remove('js3d');
  });
  if (reduced.matches) settle();
  else wake();
  return true;
}

const hero = document.querySelector('.hero');
if (!hero || !start(hero)) document.documentElement.classList.remove('js3d');
