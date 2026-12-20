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

/** Local midnights for the last `weeks` weeks, this one included: seven days a week, plus the following Monday. */
export function recentEdges(weeks: number, now = new Date()): Date[] {
  return Array.from({ length: weeks }, (_, i) => weekEdges(weeks - 1 - i, now)).flatMap((week, i) =>
    i === weeks - 1 ? week : week.slice(0, 7),
  );
}

/** Days in a row with counted time, ending at `today`. A today that has none yet doesn't end the run. */
export function streak(seconds: number[], today: number): number {
  let day = seconds[today] ? today : today - 1;
  let days = 0;
  while (seconds[day--]) days++;
  return days;
}

export const edgeParam = (edges: Date[]) => edges.map((d) => d.getTime()).join(',');

const ymd = (d: Date) => `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, '0')}-${String(d.getDate()).padStart(2, '0')}`;
export type Selection = { week: number; day: number };

/** The week and day an address names: `?week=YYYY-MM-DD` or `?day=YYYY-MM-DD`, in the reader's time zone. Anything
 *  else, and anything ahead of this week, is this week. */
export function selection(params: Pick<URLSearchParams, 'get' | 'has'>, now = new Date()): Selection {
  const raw = params.get('day') ?? params.get('week');
  const match = raw?.match(/^(\d{4})-(\d{2})-(\d{2})$/);
  if (!match) return { week: 0, day: -1 };
  const at = new Date(Number(match[1]), Number(match[2]) - 1, Number(match[3]));
  if (ymd(at) !== raw) return { week: 0, day: -1 };
  // Rounded, because a week with a clock change is an hour longer or shorter.
  const week = Math.round((weekEdges(0, now)[0].getTime() - weekEdges(0, at)[0].getTime()) / (7 * 86_400_000));
  if (week < 0) return { week: 0, day: -1 };
  return { week, day: params.has('day') ? (at.getDay() + 6) % 7 : -1 };
}

/** The query string that names a week and day, empty for this week. */
export function selectionQuery({ week, day }: Selection, now = new Date()): string {
  const dates = weekEdges(week, now);
  if (day >= 0) return `?day=${ymd(dates[day])}`;
  return week > 0 ? `?week=${ymd(dates[0])}` : '';
}

export const presets = { today: 'Today', yesterday: 'Yesterday', '7': 'Last 7 days', '30': 'Last 30 days', '90': 'Last 90 days', all: 'All time', custom: 'Custom range' };
export { ymd };

export function period(params: Pick<URLSearchParams, 'get'>, earliest?: string | null, now = new Date()) {
  const key = params.get('range') as keyof typeof presets;
  if (!Object.hasOwn(presets, key)) return null;
  const today = new Date(now.getFullYear(), now.getMonth(), now.getDate());
  const offset = (d: Date, n: number) => new Date(d.getFullYear(), d.getMonth(), d.getDate() + n);
  let end = offset(today, key === 'yesterday' ? -1 : 0);
  let start = offset(end, ['7','30','90'].includes(key) ? 1 - Number(key) : 0);
  if (key === 'all' && earliest) start = offset(new Date(earliest), 0);
  if (key === 'custom') {
    const from = params.get('from'), to = params.get('to');
    start = new Date(from + 'T00:00:00');
    end = new Date(to + 'T00:00:00');
    if (ymd(start) !== from || ymd(end) !== to || start.getFullYear() < 1970) return null;
  }
  if (!(start <= end && end <= today)) return null;
  const length = Math.round((+end - +start) / 86400000) + 1;
  return { key, label: key === 'custom' ? ymd(start) + ' – ' + ymd(end) : presets[key], dates: Array.from({length:length+1}, (_,i)=>offset(start,i)) };
}
