// SPDX-License-Identifier: AGPL-3.0-only
// The week and day being looked at. The address holds them, so back and forward work and a view can be linked.
import { goto } from '$app/navigation';
import { page } from '$app/state';
import { selection, selectionQuery, type Selection } from './week.ts';

const ranged = () => ['/', '/dashboard', '/sessions', '/projects', '/agents'].includes(page.url.pathname) && page.url.searchParams.has('range');
const current = () => ranged()
  ? {week: 0, day: -1} : selection(page.url.searchParams);

function show(next: Selection) {
  goto(page.url.pathname + selectionQuery(next), { reset: false });
}

export const chosen = {
  get week() {
    return current().week;
  },
  get day() {
    return current().day;
  },
  set day(day: number) {
    show({ week: current().week, day });
  },
  /** For links to the other pages that share the selection. */
  get query() {
    if (ranged()) {
      const fields = new URLSearchParams(page.url.search);
      fields.delete('tool');
      return '?' + fields;
    }
    return selectionQuery(current());
  },
};

/** `by` weeks further back; the day filter belongs to the week, so it clears. */
export function moveWeek(by: number) {
  show({ week: Math.max(0, current().week + by), day: -1 });
}
