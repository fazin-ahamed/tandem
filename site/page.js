// SPDX-License-Identifier: AGPL-3.0-only
'use strict';
const $ = s => document.querySelector(s), $$ = s => [...document.querySelectorAll(s)];
const calm = matchMedia('(prefers-reduced-motion: reduce)').matches;
const clamp = (x, a = 0, b = 1) => Math.min(b, Math.max(a, x));
const mix = (a, b, t) => a + (b - a) * t, ease = t => t * t * (3 - 2 * t);

const water = window.water;

/* Hero: they time your visit. Yours stops when you wander off, and your agent's doesn't. */
{
  const hero = $('.hero'), tags = $$('.tag'), words = tags.map(t => t.querySelector('span')), NAMES = ['you', 'agent'], IDLE = 6000;
  const clock = ms => { const s = ms / 1000 | 0, m = s / 60 | 0; return (m > 59 ? `${m / 60 | 0}:${String(m % 60).padStart(2, '0')}` : m) + ':' + String(s % 60).padStart(2, '0'); };
  let here = 0, all = 0, left = 0, seen = performance.now(), then = seen, awake = true, spots = [], hush = [];
  water.heads = at => { spots = at; at.forEach(([x, y], i) => { tags[i].style.transform = `translate(${x.toFixed(1)}px,${y.toFixed(1)}px) translate(-50%,-100%)`; tags[i].style.opacity = 1; }); };
  const speak = (who, line, time = 2800) => {
    words[who].textContent = line; clearTimeout(hush[who]);
    if (time) hush[who] = setTimeout(() => { words[who].textContent = NAMES[who]; }, time);
  };
  function count() {
    const now = performance.now(), dt = now - then; then = now;
    all += dt; if (awake) here += dt;
    if (awake && (document.hidden || now - seen > IDLE)) {
      awake = false; left = all; water.asleep = true; hero.classList.add('away');
      speak(0, 'zzz', 0); speak(1, 'not counted', 0); water.draw();
    }
    [here, all].forEach((ms, i) => { const text = clock(ms), b = tags[i].firstChild; if (b.textContent !== text) b.textContent = text; });
  }
  const busy = () => {
    if (document.hidden) return;
    seen = performance.now(); if (awake) return;
    count(); awake = true; water.asleep = false; hero.classList.remove('away'); water.hop?.(0);
    const away = all - left;
    speak(0, away > 60000 ? `${Math.round(away / 60000)}m away, not counted` : 'i’m up, i’m up'); speak(1, 'i kept going'); water.draw();
  };
  for (const type of ['pointermove', 'pointerdown', 'keydown', 'wheel', 'touchmove', 'scroll']) addEventListener(type, busy, { passive: true });
  document.addEventListener('visibilitychange', () => { count(); busy(); });
  count(); setInterval(count, 200);
  const LINES = [
    ['hey!', 'one more fix, then bed', 'who wrote this? oh. me.', 'ow'],
    ['on it.', 'done. next?', 'i can do this all night', 'technically i helped'],
  ], said = [0, 0];
  hero.addEventListener('click', e => {
    if (e.target.closest('a')) return;
    const box = hero.getBoundingClientRect(), size = Math.min(box.height * .3, 230);
    const who = spots.findIndex(([x, y]) => Math.abs(e.clientX - box.left - x) < size / 2 && Math.abs(e.clientY - box.top - y - size / 2) < size / 2 + 20);
    if (who >= 0) { speak(who, LINES[who][said[who]++ % LINES[who].length]); water.hop?.(who); }
  });
  $('.say .btn').addEventListener('click', () => { water.hop?.(0); setTimeout(() => water.hop?.(1), 90); });
}

/* Pick your square, and it puts that logo on and tells you what it lets Tandem know. */
{
  const seats = $$('.seat'), says = $('.says'), name = $('.told h3 span'), rows = $$('.tells li');
  let current = -1, pointed = 0;
  const line = (parts, fresh) => {
    const sum = parts.reduce((a, b) => a + b, 0);
    if (fresh) return 'i’m new, go easy on me';
    return sum >= 5.5 ? 'i tell it everything' : sum >= 3 ? 'i tell it most things' : sum >= 1.5 ? 'i say when we’re working' : 'i only say when i run';
  };
  function pick(i) {
    if (i === current) return;
    const seat = seats[i], parts = seat.dataset.tells.split(' ').map(Number);
    seats[current]?.setAttribute('aria-pressed', false);
    seat.setAttribute('aria-pressed', true);
    current = i;
    const logo = seat.querySelector('.flat').style.getPropertyValue('--logo');
    water.worn = logo.match(/url\(["']?([^"')]+)/)[1]; water.wear(water.worn); $('.worn').style.setProperty('--logo', logo);
    says.textContent = line(parts, 'new' in seat.dataset);
    name.textContent = seat.querySelector('.name').textContent;
    parts.forEach((part, n) => {
      rows[n].className = { 1: 'yes', 0: '' }[part] ?? 'some';
      rows[n].style.setProperty('--part', part);
      rows[n].querySelector('small').textContent = { 1: '', 0: 'no' }[part] ?? 'some';
    });
  }
  pick(0);
  seats.forEach((seat, i) => {
    seat.addEventListener('click', () => pick(i));
    seat.addEventListener('focus', () => { if (seat.matches(':focus-visible')) pick(i); });
    seat.addEventListener('pointerenter', e => {
      clearTimeout(pointed);
      if (e.pointerType === 'mouse') pointed = setTimeout(() => pick(i), 90);
    });
  });
  $('.seats').addEventListener('pointerleave', () => clearTimeout(pointed));
  for (const a of $$('.with a')) a.addEventListener('click', () => pick(+a.dataset.seat));
}

/* A made-up month: minutes [you, agent, both at once] for four weeks, as one stream. How wide it is is how long they worked. */
{
  const DAYS = [[75, 0, 0], [225, 105, 60], [120, 120, 0], [0, 0, 0], [285, 90, 90], [120, 195, 75], [135, 135, 120], [120, 90, 90], [180, 195, 150], [90, 180, 60], [75, 90, 60], [240, 255, 180], [180, 165, 105], [120, 120, 0], [135, 45, 45], [225, 180, 150], [0, 195, 0], [90, 105, 90], [285, 240, 180], [285, 165, 165], [75, 180, 75], [180, 270, 150], [60, 150, 0], [150, 195, 90], [45, 90, 30], [195, 210, 120], [255, 285, 180], [140, 170, 95]];
  const wake = $('.wake'), canvas = wake.querySelector('canvas'), pen = canvas.getContext('2d'), words = $('.day'), dark = matchMedia('(prefers-color-scheme: dark)');
  const hm = m => `${m / 60 | 0}h\u00a0${String(m % 60).padStart(2, '0')}m`, th = n => n + (n > 3 && n < 21 ? 'th' : ['th', 'st', 'nd', 'rd'][n % 10] ?? 'th');
  // Water has no corners, so each day runs into the ones beside it.
  const at = (x, soft) => { const all = [0, 0, 0]; let sum = 0; DAYS.forEach((day, i) => { const w = Math.exp(-(((x - i) / soft) ** 2)); sum += w; day.forEach((m, k) => { all[k] += m * w; }); }); return all.map(m => m / sum); };
  let picked = -1, w = 0, h = 0, glow = 18, columns = [], raf = 0, last = 0, onscreen = false;
  function size() {
    const k = Math.min(devicePixelRatio || 1, 2), b = canvas.getBoundingClientRect(); w = b.width; h = b.height; canvas.width = Math.round(w * k); canvas.height = Math.round(h * k); pen.setTransform(k, 0, 0, k, 0, 0);
    // How long they worked doesn't move, so each column's is worked out once.
    const across = Math.round(clamp(w / 28 / 11, 2, 4)) * 28;
    columns = Array.from({ length: across }, (_, c) => { const day = c / across * 28, ends = ease(clamp((29.4 - day) / 5)); return [day, ends, ...at(day - .5, w < 700 ? 1.5 : .95).map(m => m * ends)]; });
    draw(last);
  }
  function draw(now) {
    if (!w) return;
    const t = calm ? 2 : now / 1000, g = w / columns.length, scale = h * (w < 700 ? .78 : .92) / 345, paints = [[], [], [], []];
    for (let c = 0; c < columns.length; c++) {
      const [day, ends, you, agent, both] = columns[c], all = (you + agent - both) * scale;
      const mid = h * .5 + h * .07 * Math.sin(day * .42 - t * .35) * ends + h * .02 * Math.sin(day * 1.1 + t * .5), top = mid - all / 2, near = clamp(1.6 - Math.abs(day + .15 - glow - .5));
      for (let y = g * (c % 2 ? .5 : 1); y < h; y += g) {
        const d = y - top, ripple = Math.sin(day * .9 + y * .03 - t), swell = g * (.3 + .055 * ripple);
        if (d < 0 || d > all) { const off = Math.min(Math.abs(d), Math.abs(d - all)); if (off < 70) paints[3].push([c, y, g * (.13 + .035 * ripple) * (1 - off / 70)]); continue; }
        paints[d < (you - both) * scale ? 0 : d < you * scale ? 1 : 2].push([c, y, Math.min(swell * (1 + near * .5), g * .49)]);
      }
    }
    pen.clearRect(0, 0, w, h);
    paints.forEach((dots, i) => {
      pen.fillStyle = ['#ff7db4', '#ff6a2b', '#ffd93d', dark.matches ? '#4a6158' : '#aab0a1'][i]; pen.beginPath();
      for (const [c, y, r] of dots) { const x = (c + .5) * g; pen.moveTo(x + r, y); pen.arc(x, y, r, 0, 7); }
      pen.fill();
    });
  }
  function choose(i) {
    if (i === picked) return;
    picked = i; const [you, agent] = DAYS[i];
    words.innerHTML = you || agent ? `The ${th(i + 1)}: you <b>${hm(you)}</b>, agent <b>${hm(agent)}</b>` : `The ${th(i + 1)} was a nap.`;
    wake.setAttribute('aria-valuenow', i + 1); wake.setAttribute('aria-valuetext', words.textContent);
    if (calm) { glow = i; draw(0); }
  }
  const point = e => { const b = canvas.getBoundingClientRect(); choose(clamp((e.clientX - b.left) / b.width * 28 | 0, 0, 27)); };
  wake.addEventListener('pointermove', point); wake.addEventListener('pointerdown', point);
  wake.addEventListener('keydown', e => {
    const step = { ArrowRight: 1, ArrowUp: 1, ArrowLeft: -1, ArrowDown: -1, PageUp: 7, PageDown: -7, Home: -28, End: 28 }[e.key];
    if (step) { e.preventDefault(); choose(clamp(picked + step, 0, 27)); }
  });
  choose(18); size(); new ResizeObserver(size).observe(canvas); dark.addEventListener('change', () => draw(last));
  function frame(now) { raf = onscreen ? requestAnimationFrame(frame) : 0; if (now - last < 30) return; glow = mix(glow, picked, .22); last = now; draw(now); }
  if (!calm) new IntersectionObserver(([e]) => { onscreen = e.isIntersecting; if (onscreen && !raf) raf = requestAnimationFrame(frame); }).observe(wake);
}

/* Repo links are the one thing you can keep back, so that line swaps sides. */
$('.opt').addEventListener('click', e => {
  const button = e.currentTarget, on = button.getAttribute('aria-checked') !== 'true', focus = document.activeElement === button;
  button.setAttribute('aria-checked', on);
  $$('.side ul')[+on].append($('.repo')); if (focus) button.focus({ preventScroll: true });
  $('.choice').textContent = on ? 'Repo links go too, unless you switch them off.' : 'Repo links stay with you. The command is tandem repo-links off.';
});

/* The square one turns to the question and says its answer a word at a time. */
for (const q of $$('.ask')) {
  const texts = document.createTreeWalker(q.querySelector('p'), NodeFilter.SHOW_TEXT), nodes = []; let n = 0;
  while (texts.nextNode()) nodes.push(texts.currentNode);
  for (const node of nodes) node.replaceWith(...node.data.split(/(\s+)/).map(word => {
    if (!word.trim()) return word;
    const span = Object.assign(document.createElement('span'), { textContent: word }); span.style.setProperty('--n', n++); return span;
  }));
  q.addEventListener('toggle', () => { if (!q.open) return; const b = q.getBoundingClientRect(); water.talk({ x: b.left + scrollX + b.width / 2, y: b.top + scrollY + b.height / 2 }); });
}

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
