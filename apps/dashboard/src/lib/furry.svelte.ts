// SPDX-License-Identifier: AGPL-3.0-only
// Furry mode: the two characters as a red panda and a square with arms and legs. Kept in this browser, and shared with
// the landing page, where it is hidden. static/look.js applies it before the page draws.
let current = $state(typeof document !== 'undefined' && 'furry' in document.documentElement.dataset);

export const furry = {
  get on() {
    return current;
  },
  set on(next: boolean) {
    current = next;
    document.documentElement.toggleAttribute('data-furry', next);
    try {
      if (next) localStorage.setItem('tandem.furry', '1');
      else localStorage.removeItem('tandem.furry');
    } catch {
      // Without storage the choice lasts until the page is closed.
    }
  },
};
