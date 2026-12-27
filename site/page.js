// SPDX-License-Identifier: AGPL-3.0-only
'use strict';
const $ = s => document.querySelector(s), $$ = s => [...document.querySelectorAll(s)];

const AGENTS = [['Claude Code', 'claude-code'], ['Codex', 'codex'], ['Cursor', 'cursor'], ['GitHub Copilot', 'github-copilot'], ['Gemini CLI', 'gemini'], ['Grok Build', 'grok'], ['DeepSeek Harness', 'deepseek'], ['Snowflake Cortex Code', 'snowflake'], ['VS Code', 'visual-studio-code']];
const AMBIENT = 1.3;   // links a second while only the agent pedals
const HELD = 5.4;      // links a second while the button is down

const sections = $$('[data-ground]').map(el => ({ el, pal: PALETTE[el.dataset.ground], top: 0, height: 0, width: 0 }));
const run = $('#run'), leave = $('#leave'), you = $('#you'), agent = $('#agent'), pedal = $('#pedal');
let pitch, cogs, path, ring;
const shapes = new Map();
const shapeOf = (key, make) => { if (!shapes.has(key)) shapes.set(key, make()); return shapes.get(key); };

/* Layout: the DOM places the cogs, this threads the chain. */
function layout() {
  const W = document.documentElement.clientWidth;
  const was = pitch;
  pitch = Math.min(46, Math.max(23, W * .0262));
  if (pitch !== was) { shapes.clear(); forgetStamps(); }
  const y0 = scrollY, runBox = run.getBoundingClientRect(), runY = runBox.top + y0;
  const elements = $$('.cog');
  for (const el of elements) {
    if ('teeth' in el.dataset) el.style.setProperty('--r', el.dataset.teeth * pitch / TAU + 'px');
  }
  document.documentElement.style.setProperty('--ring', 36 * pitch / TAU + 'px');
  cogs = elements.map(el => {
    const box = el.getBoundingClientRect();
    const n = 'fit' in el.dataset ? Math.round(Math.PI * box.width / pitch) : +el.dataset.teeth;
    const cog = { el, n, r: n * pitch / TAU, dir: +el.dataset.dir, x: box.left + box.width / 2, y: box.top + y0 + box.height / 2, kind: el.dataset.kind, section: el.closest('[data-ground]') };
    return cog;
  });
  // Section heights depend on --ring, so read the run after it is set.
  const line = run.getBoundingClientRect(), lineY = line.top + scrollY;
  for (const cog of cogs) {
    if (cog.el.dataset.run === 'start') { cog.x = line.left; cog.y = lineY - cog.r; }
    if (cog.el.dataset.run === 'end') { cog.x = line.right; cog.y = lineY + cog.r; }
    const { r, n, kind } = cog;
    if (kind === 'cassette') cog.shapes = shapeOf(kind + n, () => cassetteShapes(r, pitch));
    else if (kind === 'hill') cog.shape = shapeOf(kind + n, () => cogShape(n, pitch, ringHoles(r, Math.round(n / 7), .935, .012)));
    else cog.shape = shapeOf(kind + n, () => cogShape(n, pitch, kind === 'crank' ? ringHoles(r, n > 30 ? 9 : 6, .66, n > 30 ? .165 : .2) : n < 16 ? ringHoles(r, 5, .5, .17) : []));
  }
  ring = cogs[0];
  const last = cogs[cogs.length - 1];
  path = chainPath([
    { x: ring.x + ring.r, y: -pitch * 4, r: 0, dir: 1 },
    ...cogs,
    { x: last.x + last.r + 4, y: last.y, r: 0, dir: 1 },
  ]);
  const level = path.segments.find(g => g.kind === 'line' && Math.abs(g.y - lineY) < 2 && Math.abs(g.uy) < .01);
  if (level) level.still = true;
  run.y = lineY; run.x0 = line.left; run.width = line.width;

  tally();
  for (const s of sections) {
    const box = s.el.getBoundingClientRect();
    s.top = box.top + scrollY; s.width = box.width; s.height = box.height;
  }
  fitSheet(W);
  rimBox = $('#rim').offsetWidth;
  draw();
}
let rimBox = 0;

/* One sheet, a little taller than the window, carries the whole drivetrain and follows the page down. */
const SPARE = 240;
const sheet = { el: $('#drivetrain'), ctx: null, top: 0, width: 0, height: 0, page: 0 };
function fitSheet(width) {
  const last = sections[sections.length - 1], page = last.top + last.height, height = Math.min(page, innerHeight + SPARE * 2);
  if (!sheet.ctx || width !== sheet.width || height !== sheet.height) {
    sheet.el.style.height = height + 'px';
    sheet.ctx = fitCanvas(sheet.el, width, height);
  }
  Object.assign(sheet, { width, height, page });
  moveSheet();
}
function moveSheet() {
  sheet.top = Math.round(Math.max(0, Math.min(sheet.page - sheet.height, scrollY - SPARE)));
  sheet.el.style.transform = `translateY(${sheet.top}px)`;
  const dpr = Math.min(2, devicePixelRatio || 1);
  sheet.ctx.setTransform(dpr, 0, 0, dpr, 0, -sheet.top * dpr);
}

/* Fictional session v1. The drawing scales, the three intervals stay fixed. */
const stops = $$('.story [data-minute]');
function tally() {
  const at = +leave.value;
  const reviewed = Math.min(at, +stops[0].dataset.minute);
  const counted = Math.min(at, +stops[1].dataset.minute);
  $('#mine').textContent = counted + ' min';
  $('#theirs').textContent = at + ' min';
  $('#split').textContent = reviewed + ' min estimated review · ' + (counted - reviewed) + ' min direct testing · ' + (at - counted) + ' min agent only';
  leave.setAttribute('aria-valuetext', `Minute ${at} of 30. ${counted} minutes counted for Sam.`);
  for (const button of stops) button.setAttribute('aria-pressed', button.dataset.minute === leave.value);
}
leave.addEventListener('input', () => { tally(); draw(); });
for (const button of stops) button.addEventListener('click', () => {
  leave.value = button.dataset.minute;
  tally(); draw();
});

/* Week */
let day = 5;
const dayButtons = WEEK.map((d, i) => {
  const b = document.createElement('button');
  b.type = 'button';
  b.innerHTML = `<span>${d[0]}</span><span>${hm(minutesOf(d, 'yw'))}</span>`;
  b.addEventListener('click', () => pickDay(i));
  b.addEventListener('pointerenter', e => e.pointerType === 'mouse' && pickDay(i));
  return b;
});
$('.days').append(...dayButtons);
function pickDay(i) {
  day = i;
  dayButtons.forEach((b, k) => b.setAttribute('aria-pressed', k === i));
  $('#cassette .time').textContent = hm(minutesOf(WEEK[i], 'yw'));
  $('#cassette .who').textContent = WEEK[i][0];
  if (path) draw();
}
pickDay(day);

/* Stokers */
const tiles = AGENTS.map(([, file]) => Object.assign(new Image(), { src: `assets/agents/${file}.svg`, alt: '' }));
$('#rim').append(...tiles);
const picks = AGENTS.map(([name], i) => {
  const b = document.createElement('button');
  b.type = 'button'; b.textContent = name;
  b.addEventListener('click', () => pickAgent(i));
  return b;
});
$('.picks').append(...picks);
function pickAgent(i) {
  picks.forEach((b, k) => b.setAttribute('aria-pressed', k === i));
  tiles.forEach((t, k) => t.classList.toggle('on', k === i));
  $('#wheel img').src = $('#agent img').src = tiles[i].src;
}
pickAgent(0);

/* Install tabs */
const tabs = $$('[role=tab]');
function openTab(tab) {
  $('#choose-system').hidden = !!tab;
  for (const t of tabs) {
    const on = t === tab;
    t.setAttribute('aria-selected', on); t.tabIndex = on ? 0 : -1;
    document.getElementById(t.getAttribute('aria-controls')).hidden = !on;
  }
}
tabs.forEach((t, i) => {
  t.addEventListener('click', () => openTab(t));
  t.addEventListener('keydown', e => {
    const step = { ArrowRight: 1, ArrowLeft: -1 }[e.key];
    if (!step) return;
    e.preventDefault();
    const next = tabs[(i + step + tabs.length) % tabs.length];
    openTab(next); next.focus();
  });
});
const desktop = !/android|mobile|iphone|ipad|ipod|cros/i.test(navigator.userAgent)
  && !(/Mac/.test(navigator.platform) && navigator.maxTouchPoints > 1);
const platformTab = /Win/.test(navigator.platform) ? tabs[1] : /Mac/.test(navigator.platform) ? tabs[2]
  : /Linux/.test(navigator.platform) ? tabs[0] : null;
if (desktop && platformTab) openTab(platformTab);
else {
  openTab(null);
  tabs[0].tabIndex = 0;
}

/* Headline: each note of the tune makes one letter hop. */
const letters = [];
$$('h1 .w').forEach(word => {
  const chars = [...word.textContent];
  word.textContent = '';
  for (const c of chars) {
    const i = document.createElement('i');
    i.textContent = c === ' ' ? '\u00a0' : c;
    word.append(i);
    if (c !== ' ') letters.push(i);
  }
});
let hopper = 0;
function hop() {
  if (calm.matches) return;
  letters[hopper++ % letters.length].animate(
    [{ transform: 'none' }, { transform: 'translateY(-.16em)', offset: .3 }, { transform: 'none' }],
    { duration: 380, easing: 'cubic-bezier(.3,.7,.4,1)' });
}

/* Daisy Bell, one link per eighth note. */
const SCORE = ('G5 3 E5 3 C5 3 G4 3 A4 1 B4 1 C5 1 A4 2 C5 1 G4 6 D5 3 G5 3 E5 3 C5 3 A4 1 B4 1 C5 1 D5 2 E5 1 D5 5 '
  + 'E5 1 F5 1 E5 1 D5 1 G5 2 E5 1 D5 1 C5 4 D5 1 E5 2 C5 1 A4 2 C5 1 A4 1 G4 4 G4 1 C5 2 E5 1 D5 2 G4 1 C5 2 E5 1 '
  + 'D5 1 E5 1 F5 1 G5 1 E5 1 C5 1 D5 2 G4 1 C5 6').split(' ');
const STEPS = { C: 0, D: 2, E: 4, F: 5, G: 7, A: 9, B: 11 };
const tune = [];
for (let i = 0; i < SCORE.length; i += 2) {
  const [note, octave] = SCORE[i];
  tune.push(440 * 2 ** ((STEPS[note] - 9) / 12 + (+octave - 4)));
  for (let k = 1; k < +SCORE[i + 1]; k++) tune.push(0);
}
let audio, music = true;
function pluck(freq) {
  if (!music || !audio || !freq) return;
  const t = audio.currentTime;
  for (const [ratio, level, decay] of [[1, .13, 1.1], [2, .035, .5], [5.4, .018, .09]]) {
    const o = audio.createOscillator(), g = audio.createGain();
    o.frequency.value = freq * ratio;
    g.gain.setValueAtTime(level, t); g.gain.exponentialRampToValueAtTime(.0001, t + decay);
    o.connect(g).connect(audio.destination); o.start(t); o.stop(t + decay);
  }
}
function wake() {
  try { audio ??= new AudioContext(); audio.resume(); } catch { /* no sound here */ }
}
$('#sound').addEventListener('click', e => {
  music = !music;
  e.currentTarget.textContent = music ? 'Music on' : 'Music off';
});

/* Pedalling: hold the button, or take the pedal around by hand. Backwards just freewheels. */
let holding = false, dragging = false, held = 0, crank = -.5, target = 0, pointer = 0;
const hold = $('#hold');
const press = on => { holding = on; hold.classList.toggle('held', on); if (on) wake(); };
hold.addEventListener('pointerdown', e => { try { hold.setPointerCapture(e.pointerId); } catch {} press(true); });
for (const type of ['pointerup', 'pointercancel', 'blur']) hold.addEventListener(type, () => press(false));
hold.addEventListener('contextmenu', e => e.preventDefault());
hold.addEventListener('keydown', e => { if (e.key === ' ' || e.key === 'Enter') { e.preventDefault(); press(true); } });
hold.addEventListener('keyup', () => press(false));

const angleOf = e => Math.atan2(e.pageY - ring.y, e.pageX - ring.x);
you.addEventListener('pointerdown', e => {
  if (e.pointerType !== 'mouse' && e.target !== pedal) return;
  e.preventDefault(); wake();
  you.setPointerCapture(e.pointerId);
  dragging = true; pointer = angleOf(e); target = crank;
  you.classList.add('dragging');
});
you.addEventListener('pointermove', e => {
  if (!dragging) return;
  const a = angleOf(e);
  target += Math.atan2(Math.sin(a - pointer), Math.cos(a - pointer));
  pointer = a;
});
for (const type of ['pointerup', 'pointercancel', 'lostpointercapture']) you.addEventListener(type, () => {
  dragging = false; you.classList.remove('dragging'); wake();
});

/* State: links travelled by the chain, by you, and the agent's crank. */
let pos = 0, mine = 0, theirs = 0, legs = 0, agentCrank = 1, lastY = scrollY, speed = 0, clock = 0;
const label = { you: $('#you .time'), agent: $('#agent .time') };

function step(dt) {
  let drive = 0;
  if (dragging) {
    const turn = (target - crank) * Math.min(1, dt * 20);
    crank += turn;
    drive = Math.max(0, turn) * ring.n / TAU;
    held = 0;
  } else {
    held += ((holding ? HELD : 0) - held) * Math.min(1, dt * (holding ? 5 : 9));
    if (held < .02) held = 0;
    drive = held * dt;
    crank += drive * TAU / ring.n;
  }
  const alone = calm.matches ? 0 : AMBIENT * dt;
  const roll = calm.matches ? 0 : (scrollY - lastY) / pitch * .55;
  lastY = scrollY;
  const forward = Math.max(alone, drive);
  const before = Math.floor(mine);
  mine += drive; theirs += forward;
  for (let k = before; k < Math.floor(mine); k++) {
    const note = tune[k % tune.length];
    if (note) { pluck(note); hop(); }
  }
  pos += forward + roll;
  agentCrank -= forward * TAU / 24;
  legs += drive + Math.abs(roll);
  speed += ((forward + Math.abs(roll)) / Math.max(dt, .001) - speed) * Math.min(1, dt * 8);
}

/* Drawing */
const turnOf = cog => cog.a0 + cog.dir * (pos * pitch - cog.s) / cog.r;

function drawPedal(ctx, x, y, color, pin) {
  const w = pitch * 1.9, h = pitch * .62;
  ctx.fillStyle = color; ctx.beginPath(); ctx.roundRect(x - w / 2, y - h / 2, w, h, h / 2); ctx.fill();
  ctx.fillStyle = pin; ctx.beginPath(); ctx.arc(x, y, pitch * .13, 0, TAU); ctx.fill();
}
function drawArm(ctx, cog, angle, color) {
  const L = cog.r * .8, x = cog.x + L * Math.cos(angle), y = cog.y + L * Math.sin(angle);
  ctx.strokeStyle = color; ctx.lineCap = 'round'; ctx.lineWidth = pitch * .56;
  ctx.beginPath(); ctx.moveTo(cog.x, cog.y); ctx.lineTo(x, y); ctx.stroke();
  return [x, y];
}

function drawCog(ctx, cog, pal) {
  const angle = turnOf(cog);
  if (cog.kind === 'cassette') return drawCassette(ctx, cog.x, cog.y, cog.shapes, angle, day, pal);
  const key = `${cog.kind}${cog.n} ${cog.r}`;
  ctx.save(); ctx.translate(cog.x, cog.y);
  if (cog.kind === 'wheel') {
    const R = rimBox / 2;
    ctx.save(); ctx.rotate(angle);
    stick(ctx, stamp(`rim${R}${pal.outer}`, R * 1.84, R * 1.84, c => {
      c.strokeStyle = pal.outer; c.lineWidth = 1.6; c.beginPath();
      for (let i = 0; i < 36; i++) {
        const a = i / 36 * TAU, b = a + (i % 2 ? .55 : -.55);
        c.moveTo(cog.r * .6 * Math.cos(b), cog.r * .6 * Math.sin(b)); c.lineTo(R * .84 * Math.cos(a), R * .84 * Math.sin(a));
      }
      c.stroke();
      c.lineWidth = R * .055; c.strokeStyle = pal.cog; c.beginPath(); c.arc(0, 0, R * .84, 0, TAU); c.stroke();
      c.lineWidth = R * .035; c.strokeStyle = pal.outer; c.beginPath(); c.arc(0, 0, R * .89, 0, TAU); c.stroke();
    }));
    ctx.restore();
  }
  if (cog.kind === 'crank') { ctx.fillStyle = pal.ground; ctx.beginPath(); ctx.arc(0, 0, cog.r * .9, 0, TAU); ctx.fill(); }
  // The hill is wider than the page, so it is cheaper to draw the part that shows.
  if (cog.kind === 'hill') { ctx.rotate(angle); ctx.fillStyle = pal.cog; ctx.fill(cog.shape, 'evenodd'); }
  else drawShape(ctx, key, cog.shape, pal.cog, cog.r * 2 + pitch, angle);
  ctx.restore();
}

function drawCrank(ctx, cog, pal) {
  const angle = cog === ring ? crank : agentCrank;
  const far = drawArm(ctx, cog, angle + Math.PI, pal.hub);
  drawPedal(ctx, ...far, pal.hub, pal.ground);
  const near = drawArm(ctx, cog, angle, pal.hub);
  drawPedal(ctx, ...near, pal === PALETTE.ink ? GREEN : IVORY, INK);
  ctx.fillStyle = INK; ctx.beginPath(); ctx.arc(cog.x, cog.y, cog.r * .44, 0, TAU); ctx.fill();
}

/* The bike on the last hill. You are in front. */
function drawBike(ctx, x, y, u) {
  const P = (px, py) => [x + px * u, y + py * u];
  const line = (color, width, ...points) => {
    ctx.strokeStyle = color; ctx.lineWidth = width * u; ctx.lineCap = ctx.lineJoin = 'round';
    ctx.beginPath(); points.forEach((p, i) => ctx[i ? 'lineTo' : 'moveTo'](...P(...p))); ctx.stroke();
  };
  const wheelTurn = pos * pitch / u;
  for (const wx of [-2.45, 2.45]) {
    const [cx, cy] = P(wx, -1);
    ctx.strokeStyle = INK; ctx.lineWidth = .17 * u; ctx.beginPath(); ctx.arc(cx, cy, .92 * u, 0, TAU); ctx.stroke();
    ctx.lineWidth = .035 * u; ctx.beginPath();
    for (let i = 0; i < 12; i++) { const a = wheelTurn + i / 12 * TAU; ctx.moveTo(cx, cy); ctx.lineTo(cx + .85 * u * Math.cos(a), cy + .85 * u * Math.sin(a)); }
    ctx.stroke();
  }
  const riders = [
    { bb: [-.85, -.9], seat: [-1.35, -2.5], hand: [.28, -2.95], turn: legs * .26 + pos * .26, coat: INK, skin: INK, agent: true },
    { bb: [.8, -.9], seat: [.3, -2.5], hand: [1.95, -2.95], turn: legs * .26, coat: IVORY, skin: IVORY },
  ];
  const leg = (r, extra, color) => {
    const hip = [r.seat[0] + .02, r.seat[1] - .22];
    const foot = [r.bb[0] + .42 * Math.cos(r.turn + extra), r.bb[1] + .42 * Math.sin(r.turn + extra)];
    const dx = foot[0] - hip[0], dy = foot[1] - hip[1], d = Math.min(2.18, Math.hypot(dx, dy));
    const bend = Math.atan2(dy, dx) - Math.acos(d / 2 / 1.1);
    line(color, .3, hip, [hip[0] + 1.1 * Math.cos(bend), hip[1] + 1.1 * Math.sin(bend)], foot);
    line(color, .2, [foot[0] - .12, foot[1] + .06], [foot[0] + .24, foot[1] + .06]);
  };
  riders.forEach(r => leg(r, Math.PI, r.agent ? '#0b3d2a' : '#c9c7ab'));
  const rear = [-2.45, -1], front = [2.45, -1], [r1, r2] = riders;
  line(PINE, .15, rear, r1.bb, r2.bb, [2.02, -2.05]);
  line(PINE, .15, rear, [-1.28, -2.2], r1.bb);
  line(PINE, .15, [-1.28, -2.2], [.38, -2.2], [1.98, -2.2]);
  line(PINE, .15, r2.bb, [.38, -2.2]); line(PINE, .15, r1.bb, [.36, -2.15]);
  line(PINE, .15, [1.9, -2.6], front);
  line(INK, .13, [.42, -2.3], [.18, -2.9], [.42, -2.98]);
  line(INK, .13, [1.92, -2.6], [1.86, -2.9], [2.12, -2.98]);
  for (const r of riders) {
    line(INK, .2, [r.seat[0] - .28, r.seat[1]], [r.seat[0] + .3, r.seat[1]]);
    line(INK, .13, [r.seat[0] + .06, r.seat[1] + .3], r.seat);
    leg(r, 0, r.skin);
    const hip = [r.seat[0] + .02, r.seat[1] - .22], chest = [hip[0] + .62, hip[1] - 1.1];
    line(r.coat, .56, hip, chest);
    line(r.coat, .24, [chest[0] + .04, chest[1] + .1], [chest[0] + .5, chest[1] + .72], r.hand);
    const [hx, hy] = P(chest[0] + .3, chest[1] - .72);
    ctx.fillStyle = r.coat; ctx.beginPath();
    if (r.agent) {
      ctx.roundRect(hx - .5 * u, hy - .4 * u, 1 * u, .8 * u, .26 * u); ctx.fill();
      ctx.fillStyle = GREEN; ctx.beginPath();
      ctx.arc(hx + .04 * u, hy, .11 * u, 0, TAU); ctx.arc(hx + .32 * u, hy, .11 * u, 0, TAU); ctx.fill();
    } else {
      ctx.arc(hx, hy, .43 * u, 0, TAU); ctx.fill();
      ctx.fillStyle = INK; ctx.beginPath(); ctx.arc(hx, hy - .06 * u, .47 * u, Math.PI, TAU); ctx.fill();
      ctx.beginPath(); ctx.roundRect(hx + .1 * u, hy - .16 * u, .56 * u, .12 * u, .06 * u); ctx.fill();
      ctx.beginPath(); ctx.arc(hx + .24 * u, hy + .1 * u, .055 * u, 0, TAU); ctx.fill();
    }
  }
}

function drawSection(s, pins, from, to) {
  const { ctx } = sheet, { pal, width } = s, top = Math.max(from, s.top), bottom = Math.min(to, s.top + s.height), near = { top, bottom };
  if (top >= bottom) return;
  ctx.save(); ctx.beginPath(); ctx.rect(0, top, width, bottom - top); ctx.clip();
  const here = cogs.filter(c => { const R = Math.max(c.r * 1.1 + pitch, c.kind === 'wheel' ? rimBox / 2 : 0); return c.y + R > top && c.y - R < bottom; });
  for (const cog of here) drawCog(ctx, cog, pal);
  if (s.el.id === 'minutes') {
    // Everything past the handle is hollow. Two clips cut the links exactly where it stands.
    const cut = run.x0 + run.width * (leave.value - leave.min) / (leave.max - leave.min), band = run.y - pitch;
    const clip = (rects, options) => {
      ctx.save(); ctx.beginPath(); rects.forEach(r => ctx.rect(...r)); ctx.clip();
      drawChain(ctx, pins, pitch, pal, { ...near, ...options }); ctx.restore();
    };
    clip([[0, top, width, band - top], [0, band, cut, bottom - band]], {});
    clip([[cut, band, width - cut, bottom - band]], { hollow: true });
  } else drawChain(ctx, pins, pitch, pal, near);
  for (const cog of here) if (cog.kind === 'crank') drawCrank(ctx, cog, pal);
  if (s.el.id === 'finale') {
    const hill = cogs[cogs.length - 1];
    drawBike(ctx, hill.x, hill.y - hill.r - pitch * .36, Math.min(46, Math.max(29, width * .031)));
  }
  ctx.restore();
}

const inView = s => s.top < scrollY + innerHeight && s.top + s.height > scrollY;
/* At rest only the window is painted. Moving, the whole sheet is, so scrolling never meets an empty edge. */
function draw(resting = false) {
  if (!path) return;
  if (!resting && Math.abs(scrollY - SPARE - sheet.top) > SPARE / 2) moveSheet();
  const from = resting ? scrollY : sheet.top, to = resting ? scrollY + innerHeight : sheet.top + sheet.height;
  sheet.ctx.clearRect(0, from, sheet.width, to - from);
  const pins = chainPins(path, pitch, pos, calm.matches ? 0 : Math.min(5, speed * .22), clock);
  for (const s of sections) drawSection(s, pins, from, to);
  if (inView(sections[0])) {
    const L = ring.r * .8;
    pedal.style.transform = `translate(${ring.r + L * Math.cos(crank)}px,${ring.r + L * Math.sin(crank)}px)`;
    const a = hm(mine), b = hm(theirs);
    if (label.you.textContent !== a) label.you.textContent = a;
    if (label.agent.textContent !== b) label.agent.textContent = b;
  }
  const hub = cogs.find(c => c.kind === 'wheel');
  if (inView(sections[3])) {
    const turn = turnOf(hub), R = rimBox / 2 * .87;
    tiles.forEach((t, i) => {
      const a = turn + i / tiles.length * TAU;
      t.style.transform = `translate(${R * Math.cos(a)}px,${R * Math.sin(a)}px)`;
    });
  }
}

/* Full rate while something is being moved. Alone, the agent pedals at half of it and the page sleeps in between.
   With reduced motion it sleeps until something is moved. */
let then = 0, nap = 0;
function frame(now) {
  const busy = dragging || holding || held > 0 || scrollY !== lastY;
  const dt = Math.min(.05, (now - then) / 1000); then = now; clock += dt;
  step(dt); draw(!busy);
  if (busy) requestAnimationFrame(frame);
  else nap = setTimeout(rouse, calm.matches ? 2 ** 30 : 28);
}
function rouse() {
  if (!nap) return;
  clearTimeout(nap); nap = 0;
  requestAnimationFrame(frame);
}
for (const type of ['scroll', 'pointerdown', 'keydown']) addEventListener(type, rouse, { passive: true });
calm.addEventListener('change', rouse);
layout();
requestAnimationFrame(t => { then = t; frame(t); });
let resizing;
addEventListener('resize', () => { clearTimeout(resizing); resizing = setTimeout(layout, 80); });
// Opening an answer or switching tabs moves everything below it, so thread the chain again.
new ResizeObserver(layout).observe(document.body);

/* The robot by the questions watches your pointer. */
const bot = $('#bot'), eyes = $('#bot g');
addEventListener('pointermove', e => {
  if (e.pointerType !== 'mouse' || calm.matches) return;
  const box = bot.getBoundingClientRect();
  if (!box.width || box.bottom < 0 || box.top > innerHeight) return;
  const dx = e.clientX - box.left - box.width / 2, dy = e.clientY - box.top - box.height / 2, d = Math.hypot(dx, dy) || 1;
  const reach = Math.min(1, d / 200);
  eyes.style.transform = `translate(${dx / d * 7 * reach - 2}px,${dy / d * 8 * reach}px)`;
}, { passive: true });

/* Signed in already: the ways in become your dashboard and account. */
fetch('/api/v1/me').then(r => r.ok ? r.json() : null).then(me => {
  if (!me) return;
  const name = me.display_name || me.handle;
  // Their picture, or their initial when there is none or it will not load.
  const face = () => {
    const initial = Object.assign(document.createElement('span'), { className: 'face', ariaHidden: 'true', textContent: [...name][0].toUpperCase() });
    if (!me.avatar_url) return initial;
    const img = Object.assign(new Image(30, 30), { className: 'face', src: me.avatar_url, alt: '' });
    img.onerror = () => img.replaceWith(initial);
    return img;
  };
  for (const a of document.querySelectorAll('.links a[href="/login"]')) {
    a.href = '/dashboard';
    a.title = `Continue as ${name}`;
    a.replaceChildren(face(), Object.assign(document.createElement('span'), { className: 'as', textContent: a.title }));
  }
  const account = $('.nav a[href="/login"]');
  account.href = '/settings';
  account.textContent = 'Account';
  if (me.avatar_url) account.prepend(Object.assign(new Image(26, 26), { src: me.avatar_url, alt: '', onerror() { this.remove(); } }));
  account.before(Object.assign(document.createElement('a'), { className: 'wide', href: '/dashboard', textContent: 'Dashboard' }));
}).catch(() => {});
