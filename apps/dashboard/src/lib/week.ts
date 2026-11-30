// SPDX-License-Identifier: AGPL-3.0-only
// Your week, Monday to Sunday in your own time zone.

/** Eight local midnights: the week `offset` weeks back, plus the following Monday. */
export function weekEdges(offset: number, now = new Date()): Date[] {
  const monday = new Date(now);
  monday.setHours(0, 0, 0, 0);
  monday.setDate(monday.getDate() - ((monday.getDay() + 6) % 7) - offset * 7);
  return Array.from({ length: 8 }, (_, i) => {
    const day = new Date(monday);
    day.setDate(monday.getDate() + i);
    return day;
  });
}

export const edgeParam = (edges: Date[]) => edges.map((d) => d.getTime()).join(',');
