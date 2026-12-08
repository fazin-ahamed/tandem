// SPDX-License-Identifier: AGPL-3.0-only
// The week and day being looked at, kept while moving between Overview, Projects and Activity.
export const chosen = $state({ week: 0, day: -1 });

/** `by` weeks further back; the day filter belongs to the week, so it clears. */
export function moveWeek(by: number) {
  chosen.week = Math.max(0, chosen.week + by);
  chosen.day = -1;
}
