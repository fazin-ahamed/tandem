// SPDX-License-Identifier: AGPL-3.0-only
'use strict';
const $ = s => document.querySelector(s), $$ = s => [...document.querySelectorAll(s)];
const calm = matchMedia('(prefers-reduced-motion: reduce)').matches;
const clamp = (x, a = 0, b = 1) => Math.min(b, Math.max(a, x));
const mix = (a, b, t) => a + (b - a) * t;

/* Hero: two clocks that time your visit. Yours stops when you wander off, and your agent's doesn't. */
{
  const clocks = $('.clocks'), pair = $('.pair'), rounds = $$('.pair .round'), squares = $$('.pair .square'), marks = $$('.pair .mark');
  const mugs = $$('.mug'), bubbles = $$('.bubble'), digits = $('.digits'), times = $$('.time');
  const IDLE = 6000, FLOOR = 400;
  const set = (el, all) => { for (const k in all) el.setAttribute(k, all[k]); };
  const clock = ms => { const s = ms / 1000 | 0; return `${s / 60 | 0}:${String(s % 60).padStart(2, '0')}`; };
  // near: 1 is side by side and 0 is apart. Each hop is how far one of them is off the floor.
  const spring = (at, to, k, c) => ({ at, to, k, c, speed: 0 });
  const near = spring(calm ? 1 : -.6, 1, 120, 13), hops = [spring(0, 0, 320, 14), spring(0, 0, 320, 14)];
  let here = 0, gone = 0, left = 0, seen = performance.now(), then = seen, awake = true, raf = 0, last = 0, watched = 0;

  function draw() {
    const n = near.at, breath = awake || calm ? 0 : Math.sin(performance.now() / 700) * 2.5;
    const [up, over] = hops.map(h => h.at), r = mix(162, 188, n) + breath, cx = mix(166, 228, n), cy = FLOOR - r - Math.max(0, up);
    const side = 300, sx = 340, sy = FLOOR - side - Math.max(0, over);
    // Landing squashes them a little.
    const flat = Math.max(0, -over) * .5;
    for (const el of rounds) set(el, { cx, cy: cy + Math.max(0, -up) * .5, r: Math.max(1, r) });
    for (const el of squares) set(el, { x: sx - flat / 2, y: sy + flat, width: side + flat, height: side - flat, rx: 26 });
    // One mark for each second of the minute you're on.
    const lit = (here / 1000 | 0) % 60 || (here >= 60000 ? 60 : 0), rows = ['', ''];
    for (let s = 0; s < 60; s++) {
      const a = (s + 1) / 30 * Math.PI, x = Math.sin(a), y = -Math.cos(a), from = r - 15, to = from - ((s + 1) % 5 ? 9 : 19), at = cy + Math.max(0, -up) * .5;
      rows[s < lit ? 0 : 1] += `M${(cx + x * from).toFixed(1)} ${(at + y * from).toFixed(1)}L${(cx + x * to).toFixed(1)} ${(at + y * to).toFixed(1)}`;
    }
    marks.forEach((el, i) => el.setAttribute('d', rows[i]));
    times[0].style.left = cx / 6.4 + '%'; times[1].style.left = (sx + side / 2) / 6.4 + '%';
    const edge = cx + r, mid = [mix(cx, (cx - r + Math.min(edge, sx)) / 2, .7), (Math.max(edge, sx) + sx + side) / 2];
    const size = [r * 1.32, 225];
    mugs[0].setAttribute('transform', `translate(${mid[0] - size[0] / 2} ${cy + 4 - size[0] / 2}) scale(${size[0] / 100})`);
    mugs[1].setAttribute('transform', `translate(${mid[1] - size[1] / 2} ${sy + flat + 6}) scale(${size[1] / 100})`);
    set(digits, { x: mid[1], y: sy + flat + 215 });
    [[mid[0], cy - r], [mid[1], sy]].forEach(([x, y], i) => {
      bubbles[i].style.left = x / 6.4 + '%'; bubbles[i].style.top = y / 4 + '%'; bubbles[i].style.transform = 'translate(-50%,calc(-100% - 9px))';
    });
  }
  function tick(now) {
    const dt = Math.min(.03, (now - last) / 1000 || .016) / 2; last = now;
    let moving = !awake;
    for (let n = 0; n < 2; n++) for (const s of [near, ...hops]) {
      s.speed += (s.k * (s.to - s.at) - s.c * s.speed) * dt; s.at += s.speed * dt;
      if (Math.abs(s.to - s.at) + Math.abs(s.speed) > .004 * (s === near ? 1 : 40)) moving = true; else { s.at = s.to; s.speed = 0; }
    }
    draw();
    raf = moving && onscreen ? requestAnimationFrame(tick) : 0;
  }
  let onscreen = true;
  const go = () => { if (calm) { near.at = near.to; draw(); } else if (!raf) { last = 0; raf = requestAnimationFrame(tick); } };
  new IntersectionObserver(([e]) => { if (onscreen = e.isIntersecting) go(); }).observe(clocks);
  const hop = (i, by = 1) => { if (!calm) { hops[i].speed += 620 * by; go(); } };

  function look(face, x, y) {
    const box = face.getBoundingClientRect(), a = Math.atan2(y - box.top - box.height * .4, x - box.left - box.width * .5);
    for (const pupil of face.querySelectorAll('.pupil')) pupil.style.transform = `translate(${(Math.cos(a) * 3).toFixed(2)}px,${(Math.sin(a) * 3.4).toFixed(2)}px)`;
  }
  // With no mouse about, they look at whoever is talking.
  const stare = (face, to) => { if (calm || performance.now() - watched < 3000) return; const box = to.getBoundingClientRect(); look(face, box.left + box.width / 2, box.top + box.height / 2); };

  const hush = [0, 0];
  function speak(who, words, time = 2800) {
    bubbles[who].textContent = words; bubbles[1 - who].textContent = ''; hop(who, .4); go();
    stare(mugs[1 - who], mugs[who]); stare(mugs[who], mugs[1 - who]);
    clearTimeout(hush[who]); if (time) hush[who] = setTimeout(() => { bubbles[who].textContent = ''; }, time);
  }
  let chat = 0;
  function sleep() {
    awake = false; left = gone; near.to = 0; clocks.classList.add('away'); go();
    bubbles[0].textContent = 'zzz'; clearTimeout(hush[0]);
    chat = setTimeout(() => { speak(1, 'i’ll keep going'); chat = setTimeout(() => { bubbles[0].textContent = 'zzz'; }, 3000); }, 2200);
  }
  function rise() {
    awake = true; near.to = 1; clocks.classList.remove('away'); clearTimeout(chat);
    const away = gone - left;
    speak(0, away > 60000 ? `${Math.round(away / 60000)}m away, not counted` : 'i’m up, i’m up');
    hop(0, .9);
  }
  function count() {
    const now = performance.now(), dt = now - then; then = now;
    if (awake) here += dt; else gone += dt;
    if (awake && (document.hidden || now - seen > IDLE)) sleep();
    digits.textContent = clock(here + gone);
    times[0].firstElementChild.textContent = clock(here); times[1].firstElementChild.textContent = clock(gone);
    times[1].classList.toggle('none', gone < 1000);
    if (onscreen && !raf) draw();
  }
  const busy = () => { if (document.hidden) return; seen = performance.now(); if (!awake) { count(); rise(); } };
  for (const type of ['pointermove', 'pointerdown', 'keydown', 'wheel', 'touchmove', 'scroll']) addEventListener(type, busy, { passive: true });
  document.addEventListener('visibilitychange', () => { count(); if (!document.hidden) busy(); });
  draw(); count(); go(); setInterval(count, 200);
  if (!calm) setTimeout(() => { if (awake) speak(0, 'oh, hi'); }, 1300);

  const LINES = [
    ['hey!', 'one more fix, then bed', 'who wrote this? oh. me.', 'ow'],
    ['on it.', 'done. next?', 'i can do this all night', 'technically i helped'],
  ], said = [0, 0];
  pair.addEventListener('click', e => {
    const box = pair.getBoundingClientRect(), who = (e.clientX - box.left) / box.width > .54 ? 1 : 0;
    speak(who, LINES[who][said[who]++ % LINES[who].length]); hop(who, .7);
  });
  // They perk up when you go for a button, and jump when you press it.
  for (const el of $$('.say .acts a')) {
    const both = by => { hop(0, by); setTimeout(() => hop(1, by), 90); };
    el.addEventListener('pointerenter', e => { if (e.pointerType === 'mouse') both(.4); });
    el.addEventListener('click', () => both(1.2));
  }
  // Everyone's eyes follow a mouse.
  if (!calm) addEventListener('pointermove', e => {
    if (e.pointerType !== 'mouse') return;
    watched = performance.now();
    for (const face of $$('.mug,.talker,.today .f')) {
      const box = face.getBoundingClientRect();
      if (box.bottom > 0 && box.top < innerHeight) look(face, e.clientX, e.clientY);
    }
  }, { passive: true });
}

/* Pick your square: the circle rolls to whichever agent you point at. */
{
  const grid = $('.seats'), balls = $$('.ball'), seats = $$('.seat');
  const name = $('.told h3 span'), rows = $$('.tells li'), pen = $('.told .pen');
  let current = 0, pointed = 0;
  function pick(i) {
    const seat = seats[i], moved = i !== current;
    seats[current].setAttribute('aria-pressed', false);
    seats[current = i].setAttribute('aria-pressed', true);
    // At the edges it leans out, so you see it's the round one.
    const lean = n => n + (n === 0 ? -.1 : n === 3 ? .1 : 0);
    grid.style.setProperty('--c', lean(i % 4));
    grid.style.setProperty('--r', lean(i / 4 | 0));
    if (moved && !calm) for (const ball of balls) ball.animate({ scale: [1, .82, 1.05, 1] }, { duration: 460, easing: 'ease-out' });
    name.textContent = seat.querySelector('.name').textContent;
    seat.dataset.tells.split(' ').forEach((part, n) => {
      rows[n].className = { 1: 'yes', 0: '' }[part] ?? 'some';
      rows[n].style.setProperty('--part', part);
      rows[n].querySelector('small').textContent = { 1: '', 0: 'no' }[part] ?? 'some';
    });
    pen.textContent = 'new' in seat.dataset ? 'brand new, not road tested yet' : '';
  }
  pick(0);
  seats.forEach((seat, i) => {
    seat.addEventListener('click', () => pick(i));
    seat.addEventListener('focus', () => { if (seat.matches(':focus-visible')) pick(i); });
    seat.addEventListener('pointerenter', e => {
      clearTimeout(pointed);
      if (e.pointerType === 'mouse') pointed = setTimeout(() => pick(i), 70);
    });
  });
  grid.addEventListener('pointerleave', () => clearTimeout(pointed));
}

/* A made-up month: minutes [you, agent, both at once] for four weeks. */
{
  const DAYS = [[75, 0, 0], [225, 105, 60], [120, 120, 0], [0, 0, 0], [285, 90, 90], [120, 195, 75], [135, 135, 120], [120, 90, 90], [180, 195, 150], [90, 180, 60], [75, 90, 60], [240, 255, 180], [180, 165, 105], [120, 120, 0], [135, 45, 45], [225, 180, 150], [0, 195, 0], [90, 105, 90], [285, 240, 180], [285, 165, 165], [75, 180, 75], [180, 270, 150], [60, 150, 0], [150, 195, 90], [45, 90, 30], [195, 210, 120], [255, 285, 180], [140, 170, 95]];
  const month = $('.month'), pen = $('#month .pen'), big = $('.today'), START = 18;
  const most = Math.max(...DAYS.flat()), hm = m => `${m / 60 | 0}h\u00a0${String(m % 60).padStart(2, '0')}m`;
  const th = n => n + (n > 3 && n < 21 ? 'th' : ['th', 'st', 'nd', 'rd'][n % 10] ?? 'th');
  // Where a day's circle and square go in a 100 wide box: [circle x, radius, square x, side].
  const shape = ([you, agent, both]) => {
    const r = Math.sqrt(you / most) * 27, side = Math.sqrt(agent / most) * 48;
    const lap = !you || !agent ? 0 : both ? Math.min(2 * r, side) * .5 * both / Math.min(you, agent) : -3;
    const x = 50 - (2 * r + side - lap) / 2;
    return [x + r, r, x + 2 * r - lap, side];
  };
  const set = (el, all) => { for (const k in all) el.setAttribute(k, all[k]); };
  month.innerHTML = ['Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat', 'Sun'].map(d => `<span>${d}</span>`).join('') + DAYS.map((day, i) => {
    const [you, agent, both] = day, [cx, r, sx, side] = shape(day), circle = `cx="${cx}" cy="29" r="${r}"`, square = `x="${sx}" y="${29 - side / 2}" width="${side}" height="${side}" rx="${side * .08}"`;
    return `<button type="button" aria-pressed="false" aria-label="The ${th(i + 1)}: you ${hm(you)}, agent ${hm(agent)}"><small>${i + 1}</small><svg viewBox="0 0 100 58" aria-hidden="true">${side ? `<rect ${square} fill="#ffd93d"/>` : ''}${r ? `<circle ${circle} fill="#ff7db4"/>` : ''}${both ? `<clipPath id="day${i}"><circle ${circle}/></clipPath><rect ${square} fill="#ff6a2b" clip-path="url(#day${i})"/>` : ''}${r || side ? '' : '<path d="M44 29h12" stroke="#a5bdb1" stroke-width="3" stroke-linecap="round"/>'}</svg></button>`;
  }).join('');
  // The big pair grows and shrinks into whichever day you point at.
  const days = [...month.querySelectorAll('button')], [round, square] = big.querySelectorAll('.f');
  let now = shape(DAYS[START]), raf = 0, picked = -1;
  function draw([cx, r, sx, side]) {
    // Lined up with the words above and below it.
    const edge = r ? cx - r : sx; cx -= edge; sx -= edge;
    for (const el of big.querySelectorAll('.c')) set(el, { cx, cy: 29, r });
    for (const el of big.querySelectorAll('.s')) set(el, { x: sx, y: 29 - side / 2, width: side, height: side, rx: side * .08 });
    const at = (x, d) => `translate(${x - d / 2} ${29 - d / 2}) scale(${d / 100})`;
    // Each face sits near the middle of whatever the other shape leaves free.
    const end = cx + r, right = sx + side;
    round.setAttribute('transform', at(mix(cx, (cx - r + Math.min(end, sx)) / 2, .8), r * 1.7));
    square.setAttribute('transform', at(mix(sx + side / 2, (Math.max(sx, end) + right) / 2, .8), side * .85));
  }
  function choose(i) {
    if (i === picked) return;
    days[picked]?.setAttribute('aria-pressed', false); days[picked = i].setAttribute('aria-pressed', true);
    const [you, agent] = DAYS[i], from = now, to = shape(DAYS[i]);
    pen.textContent = you || agent ? `the ${th(i + 1)}: you ${hm(you)}, agent ${hm(agent)}` : `the ${th(i + 1)} was a nap`;
    cancelAnimationFrame(raf);
    if (calm) return draw(now = to);
    let began;
    raf = requestAnimationFrame(function grow(t) {
      began ??= t;
      const p = clamp((t - began) / 420), e = 1 + 2.2 * (p - 1) ** 3 + 1.2 * (p - 1) ** 2;
      draw(now = p < 1 ? from.map((x, k) => k % 2 ? Math.max(0, mix(x, to[k], e)) : mix(x, to[k], e)) : to);
      if (p < 1) raf = requestAnimationFrame(grow);
    });
  }
  draw(now); choose(START);
  days.forEach((day, i) => { for (const type of ['pointerenter', 'focus', 'click']) day.addEventListener(type, () => choose(i)); });
}

/* Repo links are the one thing you can keep back. */
$('.opt').addEventListener('click', e => {
  const on = e.currentTarget.getAttribute('aria-checked') !== 'true';
  e.currentTarget.setAttribute('aria-checked', on);
  $('.stays .link-row').classList.toggle('on', !on); $('.goes .link-row').classList.toggle('on', on);
  $('#privacy .pen').textContent = on ? 'up to you' : 'tandem repo-links off does that';
  if (!calm) $('.goes').animate({ scale: [1, on ? 1.05 : .96, 1] }, { duration: 420, delay: on ? 160 : 0, easing: 'ease-out' });
});

/* The square one moves its mouth while it answers. */
for (const q of $$('details')) q.addEventListener('toggle', () => {
  if (!q.open || calm) return;
  $('.talker .mouth').animate([{ strokeWidth: 4.4 }, { strokeWidth: 12 }, { strokeWidth: 4.4 }], { duration: 220, iterations: 4 });
});

/* Install tabs */
const tabs = $$('[role=tab]'), thumb = $('.thumb');
function moveThumb() {
  const tab = tabs.find(t => t.getAttribute('aria-selected') === 'true');
  thumb.hidden = !tab;
  if (tab) { thumb.style.width = tab.offsetWidth + 'px'; thumb.style.transform = `translateX(${tab.offsetLeft}px)`; }
}
function openTab(tab) {
  $('#choose-system').hidden = !!tab;
  for (const t of tabs) {
    const on = t === tab;
    t.setAttribute('aria-selected', on); t.tabIndex = on ? 0 : -1;
    document.getElementById(t.getAttribute('aria-controls')).hidden = !on;
  }
  moveThumb();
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
openTab(desktop ? platformTab : null);
if (!desktop || !platformTab) tabs[0].tabIndex = 0;
addEventListener('resize', moveThumb);
document.fonts?.ready.then(moveThumb);

/* Signed in already: the ways in become your dashboard and account. */
fetch('/api/v1/me').then(r => r.ok ? r.json() : null).then(me => {
  if (!me) return;
  const name = me.display_name || me.handle;
  // Their picture, or their initial when there is none or it will not load.
  const initial = () => Object.assign(document.createElement('span'), { className: 'avatar', ariaHidden: 'true', textContent: [...name][0].toUpperCase() });
  const picture = fallback => {
    const img = Object.assign(new Image(26, 26), { className: 'avatar', src: me.avatar_url, alt: '' });
    img.onerror = () => fallback ? img.replaceWith(fallback) : img.remove();
    return img;
  };
  const enter = $('.signin');
  enter.href = '/dashboard';
  enter.title = `Continue as ${name}`;
  enter.replaceChildren(me.avatar_url ? picture(initial()) : initial(), Object.assign(document.createElement('span'), { className: 'as', textContent: enter.title }));
  const account = $('.account');
  account.href = '/settings';
  account.textContent = 'Account';
  if (me.avatar_url) account.prepend(picture());
  account.before(Object.assign(document.createElement('a'), { className: 'wide', href: '/dashboard', textContent: 'Dashboard' }));
}).catch(() => {});
