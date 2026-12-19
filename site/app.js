/* SPDX-License-Identifier: AGPL-3.0-only */
(() => {
const $ = s => document.querySelector(s), $$ = s => [...document.querySelectorAll(s)];
const reduce = matchMedia('(prefers-reduced-motion: reduce)').matches;
const CMD = { unix: "curl -fsSL https://app.tandem.fazin.surf/install.sh | sh", win: "irm https://app.tandem.fazin.surf/windows.txt | iex", prompt: "Install the Tandem time tracker for me. Run: curl -fsSL https://app.tandem.fazin.surf/install.sh | sh (on Windows: irm https://app.tandem.fazin.surf/windows.txt | iex). Show me the changes it lists. If I agree, run the installed tandem with setup --yes, and I’ll approve this computer in my browser." };

/* pen notes draw in once, as they reach the screen */
if (!reduce && 'IntersectionObserver' in window) {
  const io = new IntersectionObserver(es => es.forEach(e => { if (e.isIntersecting) { e.target.classList.add('drawn'); io.unobserve(e.target); } }), { rootMargin: '0px 0px -15% 0px' });
  $$('.inked').forEach(el => { el.classList.add('armed'); io.observe(el); });
}

/* step away and the mark stretches apart; come back and it springs together */
let last = performance.now(), away = false;
const FAV = { here: "assets/favicon.svg", away: "assets/favicon-away.svg" };
['pointermove','pointerdown','keydown','scroll','touchstart','wheel'].forEach(e => addEventListener(e, () => { last = performance.now(); if (away) set(false); }, { passive: true }));
function set(a) { away = a; document.body.classList.toggle('away', a); $('#fav').href = a ? FAV.away : FAV.here; }
setInterval(() => { if (!away && performance.now() - last > 3000) set(true); }, 250);


/* the hero card: this tab is tracked like a real session */
const JOBS = [
  { done: 'fixed. probably.' },
  { done: 'renamed 412 things' },
  { done: 'bigger. happy?', fx: () => { const t = $('.live-tile'); t.classList.add('big'); setTimeout(() => t.classList.toggle('big', false), 2200); } },
];
const STREAKS = [[30e3, 'on a roll'], [60e3, '1 min streak. hydrate.'], [120e3, '2 minutes. go outside.'], [300e3, '5 min?! just install it.']];
const RUN = 9000, IDLE = 3000, SLEEP = 30000, WIN = 90000, TITLE = document.title;
let ct = 0, al = 0, al0 = 0, st = 0, nextStreak = 0, job = null, jobEnd = 0, asleep = false, tick = performance.now();
const queue = [], lanes = { you: [], ag: [] };
const note = $('#note');
const fmt = ms => { const s = ms / 1000 | 0; return (s / 60 | 0) + ':' + String(s % 60).padStart(2, '0'); };
const say = (el, t) => { if (el && el.textContent !== t) el.textContent = t; };
const tell = (...lines) => { queue.length = 0; const now = performance.now(); lines.forEach((t, i) => queue.push([t, now + i * 3000, now + (i + 1) * 3000])); };
const press = b => $$('.job').forEach(x => x.setAttribute('aria-pressed', String(x === b)));
const grow = (lane, k, now) => { if (!k) return; const a = lanes[lane], l = a[a.length - 1]; if (l && l.k === k && now - l.e < 400) l.e = now; else a.push({ k, s: now, e: now }); };
const draw = (lane, now) => {
  const a = lanes[lane] = lanes[lane].filter(x => x.e > now - WIN);
  $('#lane-' + lane).innerHTML = a.map(x => `<i class="seg seg--${x.k}" style="left:${Math.max(0, (x.s - now + WIN) / WIN * 100).toFixed(2)}%;width:${((Math.min(x.e, now) - Math.max(x.s, now - WIN)) / WIN * 100).toFixed(2)}%"></i>`).join('');
};
$$('.job').forEach(b => b.addEventListener('click', () => {
  press(null); void b.offsetWidth; press(b);
  al0 = al; job = +b.dataset.job; jobEnd = performance.now() + RUN; queue.length = 0;
  document.body.classList.toggle('working', true);
}));
if ($('#lane-you')) { $('#lane-you').innerHTML = $('#lane-ag').innerHTML = ''; }
setInterval(() => {
  const now = performance.now(), dt = now - tick; tick = now;
  const active = !document.hidden && now - last < IDLE, running = job !== null && now < jobEnd;
  if (active) { ct += dt; st += dt; } else { st = 0; nextStreak = 0; if (running) al += dt; }
  grow('you', active ? (running ? 'with' : 'you') : null, now);
  grow('ag', running ? (active ? 'with' : 'alone') : null, now);
  draw('you', now); draw('ag', now);
  if (job !== null && now >= jobEnd) {
    const j = JOBS[job], alone = al - al0 > 400; job = null;
    document.body.classList.toggle('working', false); press(null);
    j.fx && j.fx();
    alone ? tell(j.done, 'see? not your time.') : tell(j.done, 'you watched. counted.');
  }
  if (nextStreak < STREAKS.length && st >= STREAKS[nextStreak][0]) {
    tell(STREAKS[nextStreak++][1]);
    const k = $('#streak'); k.classList.toggle('hot', false); void k.offsetWidth; k.classList.toggle('hot', true);
  }
  if (!asleep && now - last > SLEEP) { asleep = true; document.body.classList.toggle('asleep', true); document.title = 'you there? · Tandem'; }
  if (asleep && active) { asleep = false; document.body.classList.toggle('asleep', false); document.title = TITLE; tell('oh hey. welcome back.'); }
  if (!st) $('#streak').classList.toggle('hot', false);
  while (queue.length && queue[0][2] < now) queue.shift();
  const q = queue[0];
  const line = q && q[1] <= now ? q[0]
    : asleep ? 'you there?'
    : running && !active ? 'it kept going alone'
    : running ? 'now let go of the mouse'
    : !active ? 'nothing counts now'
    : 'that’s you. right now.';
  say(note, line); say($('#note-m'), line);
  say($('#status'), asleep ? 'Asleep' : active ? 'Recording' : 'Idle');
  say($('#m-ct'), fmt(ct)); say($('#m-al'), fmt(al)); say($('#m-st'), fmt(st)); say($('#m-tot'), fmt(ct) + ' counted');
}, 250);


/* nav: fold on scroll, a highlight that follows the section you're in */
const nav = $('#nav'), ind = $('.ind'), navLinks = $$('.links a');
let navTick = false, current = null, hovering = false;
const fold = () => { nav.classList.toggle('scrolled', scrollY > 24); navTick = false; };
addEventListener('scroll', () => { if (!navTick) { navTick = true; requestAnimationFrame(fold); } }, { passive: true }); fold();
const place = (a, jump) => {
  if (!a) { ind.classList.toggle('show', false); return; }
  ind.classList.toggle('jump', !!jump || !ind.classList.contains('show'));
  ind.style.width = a.offsetWidth + 'px'; ind.style.transform = `translateX(${a.offsetLeft}px)`;
  void ind.offsetWidth; ind.classList.toggle('jump', false); ind.classList.toggle('show', true);
};
const byId = new Map(navLinks.map(a => [a.getAttribute('href').slice(1), a]));
if ('IntersectionObserver' in window) {
  const spy = new IntersectionObserver(es => es.forEach(e => {
    if (!e.isIntersecting) return;
    current = byId.get(e.target.id) || null;
    navLinks.forEach(a => a.classList.toggle('on', a === current));
    if (!hovering) place(current);
  }), { rootMargin: '-45% 0px -54% 0px' });
  $$('main>section').forEach(sec => spy.observe(sec));
}
if (matchMedia('(hover: hover) and (pointer: fine)').matches) {
  navLinks.forEach(a => a.addEventListener('pointerenter', () => { hovering = true; navLinks.forEach(x => x.classList.toggle('hot', x === a)); place(a); }));
  $('.links').addEventListener('pointerleave', () => { hovering = false; navLinks.forEach(x => x.classList.toggle('hot', false)); place(current); });
}
const menu = $('.menu');
const openMenu = o => { nav.classList.toggle('open', o); menu.setAttribute('aria-expanded', String(o)); };
menu.addEventListener('click', () => openMenu(!nav.classList.contains('open')));
$$('.sheet a').forEach(a => a.addEventListener('click', () => openMenu(false)));
addEventListener('keydown', e => { if (e.key === 'Escape') openMenu(false); });

/* copy */
$$('[data-copy]').forEach(b => b.addEventListener('click', () => {
  navigator.clipboard?.writeText(CMD[b.dataset.copy]);
  b.classList.add('done'); b.querySelector('span').textContent = 'Copied';
  clearTimeout(b._t); b._t = setTimeout(() => { b.classList.remove('done'); b.querySelector('span').textContent = 'Copy'; }, 1600);
}));

/* tabs: arrow keys move, panels follow */
$$('[role=tablist]').forEach(list => {
  const tabs = [...list.querySelectorAll('[role=tab]')];
  const sel = (t, focus) => { tabs.forEach(x => { const on = x === t; x.setAttribute('aria-selected', on); x.tabIndex = on ? 0 : -1; $('#' + x.getAttribute('aria-controls')).hidden = !on; }); if (focus) t.focus(); };
  tabs.forEach((t, i) => { t.addEventListener('click', () => sel(t)); t.addEventListener('keydown', e => { const d = e.key === 'ArrowRight' ? 1 : e.key === 'ArrowLeft' ? -1 : 0; if (d) sel(tabs[(i + d + tabs.length) % tabs.length], true); }); });
  if (list.id === '' && /Win/.test(navigator.platform)) sel(tabs.find(t => /win/.test(t.id)) || tabs[0]);
});
})();
