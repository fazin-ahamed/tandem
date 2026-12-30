// SPDX-License-Identifier: AGPL-3.0-only
// What the review pages share: how a sent project's days become the picture, and the words for where it stands.
import type { Schemas } from './api/client.ts';
import { duration, monthDay } from './format.ts';
import type { DayTotals } from './overview.ts';

export const time = (ms: number) => duration(ms / 1000);

/** The UTC days a program counts by, as dates that read the same in every time zone. */
export function picture(days: Schemas['SentDay'][]): { dates: Date[]; days: DayTotals[] } {
  return {
    dates: days.map((day) => localDate(day.date)),
    days: days.map((day) => ({ counted: (day.you_ms + day.with_ms) / 1000, withAgent: day.with_ms / 1000, alone: day.alone_ms / 1000 })),
  };
}

export function localDate(ymd: string): Date {
  const [year, month, day] = ymd.split('-').map(Number);
  return new Date(year, month - 1, day);
}

export function totals(days: Schemas['SentDay'][]) {
  return days.reduce((sum, d) => ({ you: sum.you + d.you_ms, with: sum.with + d.with_ms, alone: sum.alone + d.alone_ms }), { you: 0, with: 0, alone: 0 });
}

/** "Dec 15", from a timestamp. */
export const on = (iso: string) => monthDay.format(new Date(iso));

export function waited(iso: string, now = Date.now()): string {
  const days = Math.floor((now - new Date(iso).getTime()) / 86_400_000);
  return days < 1 ? 'Today' : days === 1 ? '1 day' : `${days} days`;
}

/** What kind of look it needs, and how loudly to say so. */
export const KIND: Record<string, [string, string]> = {
  replied: ['Maker replied', 'is-good'],
  asked: ['Awaiting reply', 'is-warn'],
  first: ['First look', 'is-quiet'],
  update: ['Update', 'is-warn'],
  fixes: ['Back with fixes', 'is-warn'],
  second: ['Second person', 'is-bad'],
};

/** Where an answered or waiting project stands, for whoever sent it and for reviewers. */
export const STATE: Record<string, [string, string]> = {
  waiting: ['Waiting', 'is-quiet'],
  held: ['On hold', 'is-warn'],
  second: ['Needs a second person', 'is-warn'],
  fixes: ['Needs fixes', 'is-warn'],
  approved: ['Approved', 'is-good'],
  declined: ['Not accepted', 'is-bad'],
};

export const count = (n: number, word: string) => `${n} ${word}${n === 1 ? '' : 's'}`;
/** Without the scheme, as people say it. */
export const bare = (url: string) => url.replace(/^https:\/\/(www\.)?/, '').replace(/\/$/, '');

export function utc(ms: number) {
  return new Date(ms).toISOString().slice(0, 19).replace('T', ' ') + ' UTC';
}

/** Internal consistency only. No activity pattern or amount of agent use is evidence of intent. */
export function checkDays(it: Pick<Schemas['Case'], 'from_ms' | 'to_ms' | 'days' | 'total_ms'>) {
  if (!it.days?.length) return 'unavailable';
  let total = 0;
  let previous = -Infinity;
  for (const day of it.days) {
    const start = Date.parse(day.date + 'T00:00:00Z');
    const length = Math.min(it.to_ms, start + 86_400_000) - Math.max(it.from_ms, start);
    const counted = day.you_ms + day.with_ms;
    if (!Number.isFinite(start) || start <= previous || length <= 0 || counted > length ||
        day.you_ms < 0 || day.with_ms < 0 || day.alone_ms < 0) return 'inconsistent';
    previous = start;
    total += counted;
  }
  return total === it.total_ms ? 'balanced' : 'inconsistent';
}

/** How a finding is filed, the most serious first. */
export const GROUPS = [
  ['conflict', 'Doesn’t add up', 'is-bad'],
  ['ask', 'Worth asking', 'is-warn'],
  ['unknown', 'Couldn’t check', 'is-quiet'],
  ['clear', 'Backs it up', 'is-good'],
] as const satisfies readonly (readonly [Schemas['Weight'], string, string])[];

/** "Dec 14, Dec 15 and 4 more", from UTC dates. */
export function dates(days: string[], most = 6): string {
  const named = days.slice(0, days.length > most ? most - 1 : most).map((d) => monthDay.format(localDate(d)));
  const rest = days.length - named.length;
  if (rest) return `${named.join(', ')} and ${rest} more`;
  return named.length < 2 ? (named[0] ?? '') : `${named.slice(0, -1).join(', ')} and ${named.at(-1)}`;
}

/** "Boba Drops approved it for 5h on Dec 2". Hack Club's list doesn't always say for how long. */
export const approvedBefore = (e: Schemas['Earlier']) => `${e.program} approved it ${e.counted_ms == null ? '' : `for ${time(e.counted_ms)} `}on ${on(e.approved_at)}`;

/** Every day from the first to the last one with counted time or a commit, so gaps show as gaps. */
export function beside(days: Schemas['SentDay'][], code: Schemas['CodeDay'][]) {
  const all = [...days, ...code].map((d) => Date.parse(d.date + 'T00:00:00Z'));
  if (!all.length) return [];
  const counted = new Map(days.map((d) => [d.date, d]));
  const commits = new Map(code.map((d) => [d.date, d]));
  const last = Math.max(...all);
  const rows = [];
  for (let at = Math.min(...all); at <= last; at += 86_400_000) {
    const date = new Date(at).toISOString().slice(0, 10);
    const [day, made] = [counted.get(date), commits.get(date)];
    rows.push({ date, you: day?.you_ms ?? 0, with: day?.with_ms ?? 0, commits: made?.commits ?? 0, arrived: made?.arrived ?? 0 });
  }
  return rows;
}
