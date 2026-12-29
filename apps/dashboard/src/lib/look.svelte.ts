// SPDX-License-Identifier: AGPL-3.0-only
// Light, dark or whatever the computer uses. Kept in this browser; static/look.js applies it before the page draws.
export const LOOKS = [
  { value: 'auto', label: 'Match my computer' },
  { value: 'light', label: 'Light' },
  { value: 'dark', label: 'Dark' },
] as const;
export type Look = (typeof LOOKS)[number]['value'];

function read(): Look {
  const set = typeof document === 'undefined' ? undefined : document.documentElement.dataset.look;
  return set === 'light' || set === 'dark' ? set : 'auto';
}

let current = $state<Look>(read());

export const look = {
  get value() {
    return current;
  },
  set value(next: Look) {
    current = next;
    if (next === 'auto') delete document.documentElement.dataset.look;
    else document.documentElement.dataset.look = next;
    try {
      if (next === 'auto') localStorage.removeItem('tandem.look');
      else localStorage.setItem('tandem.look', next);
    } catch {
      // Without storage the choice lasts until the page is closed.
    }
  },
};
