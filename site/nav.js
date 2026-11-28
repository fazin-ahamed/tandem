// SPDX-License-Identifier: AGPL-3.0-only
// The header spreads across the hero, then gathers into a floating bar. One highlight slides between its links.
const nav = document.querySelector('.nav');
const links = [...nav.querySelectorAll('.nav-links a')];
const ink = nav.querySelector('.nav-ink');
const footer = document.querySelector('.closing');
let current = null;
let pointed = null;
let queued = false;

function place() {
  const link = pointed || current;
  ink.classList.toggle('is-on', Boolean(link));
  if (!link) return;
  ink.style.width = `${link.offsetWidth}px`;
  ink.style.transform = `translateX(${link.offsetLeft}px)`;
}

function read() {
  queued = false;
  nav.classList.toggle('is-top', scrollY < 40);
  const line = innerHeight * 0.45;
  const passed = element => element.getBoundingClientRect().top <= line;
  const next = passed(footer) ? null : links.findLast(link => passed(document.querySelector(link.hash))) || null;
  if (next === current) return;
  current?.removeAttribute('aria-current');
  current = next;
  current?.setAttribute('aria-current', 'location');
  place();
}

addEventListener('scroll', () => {
  if (!queued) { queued = true; requestAnimationFrame(read); }
}, { passive: true });
for (const link of links) {
  for (const type of ['pointerenter', 'focus']) link.addEventListener(type, () => { pointed = link; place(); });
  for (const type of ['pointerleave', 'blur']) link.addEventListener(type, () => { pointed = null; place(); });
}
// the links move while the bar changes shape
const watch = new ResizeObserver(place);
watch.observe(nav.querySelector('.nav-links'));
watch.observe(nav.querySelector('.nav-bar'));
nav.querySelector('.nav-bar').addEventListener('transitionend', place);
read();
