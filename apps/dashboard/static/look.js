// SPDX-License-Identifier: AGPL-3.0-only
// Runs before the first paint, so a light or dark choice made in Settings, or furry mode, never flashes the other one. It is a file of
// its own because the page's content policy only runs scripts from this site.
try {
  const look = localStorage.getItem('tandem.look');
  if (look === 'light' || look === 'dark') document.documentElement.dataset.look = look;
  if (localStorage.getItem('tandem.furry')) document.documentElement.dataset.furry = '';
} catch {
  // Storage can be blocked. The page then follows the computer.
}
