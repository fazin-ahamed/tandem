/* SPDX-License-Identifier: AGPL-3.0-only */
(() => {
  const $ = selector => document.querySelector(selector);

  // The dashboard leaves a display hint on the parent domain. Cookies can be blocked.
  let signedIn = false;
  try { signedIn = /(?:^|;\s*)tandem_signed_in=1(?:;|$)/.test(document.cookie); } catch {}
  if (signedIn) {
    $('#nav-signin').href = $('#hero-signup').href = 'https://app.tandem.fazin.surf/';
    $('#nav-signin').textContent = 'Dashboard';
    $('#hero-signup').textContent = 'Open your dashboard';
  }

  const os = /Win/.test(navigator.platform) ? 'win' : /Mac/.test(navigator.platform) ? 'mac' : 'linux';
  const platform = $('#tt-' + os);
  if (!/Android|iPhone|iPad|Mobi/.test(navigator.userAgent) && navigator.maxTouchPoints < 2) {
    $('#hero-dl span').textContent = 'Download for ' + platform.textContent;
  }
  const tabs = [...document.querySelectorAll('[role=tab]')];
  function selectTab(selected) {
    for (const tab of tabs) {
      const on = tab === selected;
      tab.setAttribute('aria-selected', on);
      tab.tabIndex = on ? 0 : -1;
      document.getElementById(tab.getAttribute('aria-controls')).hidden = !on;
    }
  }
  tabs.forEach((tab, i) => {
    tab.addEventListener('click', () => selectTab(tab));
    tab.addEventListener('keydown', e => {
      if (e.key !== 'ArrowRight' && e.key !== 'ArrowLeft') return;
      e.preventDefault();
      const next = tabs[(i + (e.key === 'ArrowRight' ? 1 : -1) + tabs.length) % tabs.length];
      selectTab(next);
      next.focus();
    });
  });
  selectTab(platform);

  // Inner SVG elements keep time. Scrolling winds their parent groups independently.
  const reduced = matchMedia('(prefers-reduced-motion: reduce)');
  const hands = [$('#short'), $('#long'), $('#second')];
  const winding = [30, 360, 540];
  const sweeps = hands.map((hand, i) => hand.firstElementChild.animate(
    [{ transform: 'rotate(0deg)' }, { transform: 'rotate(360deg)' }],
    { duration: [43200000, 3600000, 60000][i], iterations: Infinity }
  ));
  function syncTime() {
    const now = new Date();
    const ms = ((now.getHours() * 60 + now.getMinutes()) * 60 + now.getSeconds()) * 1000 + now.getMilliseconds();
    for (const sweep of sweeps) {
      if (reduced.matches || document.hidden) sweep.pause();
      else sweep.play();
      sweep.currentTime = ms;
    }
  }

  const passage = $('#passage'), sky = $('#sky'), art = $('.artwork'), mark = $('#dial-mark');
  const intro = [$('#intro'), $('#nav'), $('#scroll')];
  const arrival = $('#arrival'), slot = $('#slot'), actions = $('.act');
  const copy = [$('#wordmark'), $('#arrival p'), actions];
  const guide = $('#guide'), home = $('#home'), links = $('.links');
  const targets = [...links.children].reverse().map(link => [link, $(link.hash)]);
  const part = (x, a, b) => Math.min(1, Math.max(0, (x - a) / (b - a)));
  // Cubic Bézier with horizontal tangents. Keep each phase tied to scroll, even in reverse.
  const smooth = t => t * t * (3 - 2 * t);
  const ease = (x, a, b) => smooth(part(x, a, b));
  // Damped spring (mass 1, stiffness 100, damping 10), normalized at the third turning point.
  function spring(t) {
    const angle = 3 * Math.PI * t;
    const decay = Math.exp(-angle / Math.sqrt(3));
    return (1 - decay * (Math.cos(angle) + Math.sin(angle) / Math.sqrt(3))) / (1 + Math.exp(-Math.PI * Math.sqrt(3)));
  }
  // Let the bar finish settling even when a flick skips the entire docking sequence.
  if (CSS.supports('transition-timing-function', 'linear(0, 1)')) {
    const stops = Array.from({ length: 31 }, (_, i) => spring(i / 30).toFixed(4));
    guide.style.setProperty('--spring', `linear(${stops})`);
  }
  let dx, dy, lift, start, distance, rowY, logoY, logoX, logoScale, linksX, bar;
  let lastSection, previousY, previous, frame;

  function layout() {
    document.documentElement.classList.toggle('wind', !reduced.matches);
    art.style.transform = 'none';
    const stage = sky.getBoundingClientRect(), origin = art.getBoundingClientRect();
    dx = stage.width / 2 - origin.left - origin.width / 2;
    dy = stage.height / 2 - (origin.top - stage.top + origin.height / 2);
    distance = Math.max(1, passage.offsetHeight - sky.offsetHeight);
    const space = mark.offsetWidth;
    lift = stage.height / 2 - $('#wordmark').offsetTop + space * .6;
    start = reduced.matches ? 1 : origin.width * .12 / space;

    // Align the sticky bar with the link row reserved below Connect.
    bar = guide.offsetHeight;
    rowY = slot.offsetTop + (slot.offsetHeight - bar) / 2;
    guide.style.setProperty('--raise', arrival.offsetHeight - rowY + 'px');
    logoY = stage.height / 2 - lift - bar / 2;
    logoX = stage.width / 2 - home.offsetLeft - home.offsetWidth / 2;
    linksX = stage.width / 2 - links.offsetLeft - links.offsetWidth / 2;
    logoScale = space * .78 / home.firstElementChild.clientWidth;
    previousY = previous = -1;
    paint();
  }

  function dock(y) {
    const parked = y >= rowY;
    const glide = parked ? 1 : part(y, 0, Math.max(86, logoY + 48));
    const left = 1 - smooth(glide);
    const align = ease(y / rowY, .36, 1);
    const top = logoY * (1 - glide) ** 2 - (rowY - y);
    mark.style.visibility = y > 0 && !reduced.matches ? 'hidden' : '';
    home.style.visibility = y > 0 ? '' : 'hidden';
    home.style.transform = parked ? '' : `translate(${logoX * left}px,${top}px) scale(${1 + (logoScale - 1) * left})`;
    links.style.transform = parked ? '' : `translateX(${linksX * (1 - align)}px)`;
    guide.style.setProperty('--tone', align * 100 + '%');
    guide.classList.toggle('docked', y >= rowY - 28);
    guide.style.setProperty('--shade', ease(y, rowY - 28, rowY));
    for (const el of copy) {
      const opacity = reduced.matches ? 1 : ease(el.offsetTop - y, bar * .55, Math.min(el.offsetTop, bar + 48));
      el.style.opacity = opacity;
      el.style.pointerEvents = opacity < .1 ? 'none' : '';
    }
  }

  function currentSection() {
    const line = scrollY + bar + innerHeight * .24;
    const bottom = scrollY + innerHeight >= document.documentElement.scrollHeight - 2;
    const section = bottom ? targets[0][0] : targets.find(([, el]) => el.offsetTop <= line)?.[0];
    if (lastSection === section) return;
    lastSection?.removeAttribute('aria-current');
    section?.setAttribute('aria-current', 'location');
    lastSection = section;
  }

  function paint() {
    frame = 0;
    const p = reduced.matches ? 0 : part(scrollY, 0, distance);
    const y = reduced.matches ? rowY : Math.min(rowY, Math.max(0, scrollY - arrival.offsetTop));
    currentSection();
    if (previousY !== y) {
      dock(y);
      previousY = y;
    }
    if (previous === p) return;
    previous = p;

    const wind = ease(p, 0, .8), fold = ease(p, .36, .8), center = ease(p, .03, .57);
    art.style.transform = `translate(${dx * center}px,${dy * center - lift * ease(p, .67, 1)}px)`;
    for (const el of intro) {
      el.style.opacity = 1 - ease(p, .015, .24);
      el.style.pointerEvents = p > .23 ? 'none' : '';
    }
    $('#intro').style.transform = `translateY(${-36 * ease(p, 0, .28)}px)`;
    $('#stars').style.opacity = 1 - ease(p, .36, .98);
    $('#face').style.transform = $('#hands').style.transform = `scale(${1 - .98 * fold})`;
    $('#rim').style.opacity = 1 - ease(p, .33, .66);
    $('#face').style.opacity = 1 - ease(p, .6, .78);
    $('#hands').style.opacity = 1 - ease(p, .72, .8);
    hands.forEach((hand, i) => { hand.style.transform = `rotate(${winding[i] * wind}deg)`; });
    const grow = spring(part(p, .68, 1));
    mark.style.transform = `translate(-50%,-50%) scale(${start + (.78 - start) * grow})`;
    const show = reduced.matches ? 1 : ease(p, .72, .95);
    guide.style.opacity = arrival.style.opacity = show;
    guide.style.visibility = show ? '' : 'hidden';
    arrival.style.pointerEvents = show < .5 ? 'none' : '';
  }

  // Tabbing across the transition must expose the focused link immediately.
  document.addEventListener('focusin', e => {
    if (reduced.matches) return;
    if (arrival.contains(e.target) && (previous < .95 || actions.style.opacity < .1)) {
      arrival.scrollIntoView({ behavior: 'instant' });
    }
    if (sky.contains(e.target) && previous > .02) passage.scrollIntoView({ behavior: 'instant' });
  });
  addEventListener('scroll', () => {
    if (!frame) frame = requestAnimationFrame(paint);
  }, { passive: true });
  addEventListener('resize', layout);
  reduced.addEventListener('change', () => { syncTime(); layout(); });
  document.addEventListener('visibilitychange', syncTime);
  syncTime();
  document.fonts.ready.then(layout);
  layout();
})();
