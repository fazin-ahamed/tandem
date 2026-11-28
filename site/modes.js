// SPDX-License-Identifier: AGPL-3.0-only
// The hero's three kinds of minute. Choosing one reshapes the 3D mark. They play through once on load,
// then move only when asked, so nothing needs a pause control.
const RESULTS = {
  you: 'Counted. It’s your own work.',
  tandem: 'Counted. You and your agent, together.',
  agent: 'Not counted. The agent ran without you.',
};
const TOUR = [['you', 700], ['agent', 1900], ['tandem', 3200]]; // all settled within five seconds

const hero = document.querySelector('.hero');
const buttons = [...hero.querySelectorAll('[data-mode]')];
const result = hero.querySelector('.readout-result');
const readout = hero.querySelector('.readout');
let tour = [];

function show(mode) {
  for (const button of buttons) button.setAttribute('aria-pressed', String(button.dataset.mode === mode));
  result.textContent = RESULTS[mode];
  readout.dataset.state = mode;
  hero.dataset.session = mode;
  hero.dispatchEvent(new CustomEvent('session', { detail: mode }));
}

function choose(mode) {
  tour.forEach(clearTimeout);
  result.setAttribute('aria-live', 'polite'); // announced only once a person is choosing, not during the tour
  show(mode);
}

for (const button of buttons) {
  button.addEventListener('click', () => choose(button.dataset.mode));
  button.addEventListener('pointerenter', event => { if (event.pointerType === 'mouse') choose(button.dataset.mode); });
}
if (!matchMedia('(prefers-reduced-motion: reduce)').matches) {
  tour = TOUR.map(([mode, delay]) => setTimeout(show, delay, mode));
}
