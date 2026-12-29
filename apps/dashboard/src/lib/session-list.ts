// SPDX-License-Identifier: AGPL-3.0-only
// The Sessions page's list: sittings sorted into who was working, and grouped by day, newest first.
import type { Session } from './timeline.ts';

export type Kind = 'agent' | 'you' | 'alone';
export type Filter = 'all' | Kind;

/** Who was working: your agent alongside you, you on your own, or the agent alone (not counted). */
export function kind(s: Session): Kind {
  if (!s.counted) return 'alone';
  return s.withAgent || s.alone ? 'agent' : 'you';
}

/** The word under a sitting's time. */
export const kindWord = (s: Session) => (!s.counted ? 'not counted' : s.withAgent ? 'in tandem' : 'just you');

export const keyOf = (s: Session) => `${s.project}-${s.start}`;

export type DayGroup = { date: Date; counted: number; sessions: Session[] };

/** One group per day that had a sitting, newest day first, each day's sittings newest first. */
export function groupByDay(days: { date: Date; sessions: Session[] }[], filter: Filter = 'all'): DayGroup[] {
  return days
    .map(({ date, sessions }) => ({
      date,
      counted: sessions.reduce((a, s) => a + s.counted, 0),
      sessions: sessions.filter((s) => filter === 'all' || kind(s) === filter).sort((a, b) => b.start - a.start),
    }))
    .filter((g) => g.sessions.length)
    .sort((a, b) => b.date.getTime() - a.date.getTime());
}

// Keep the detail panel on a visible sitting. A hidden selection must not trigger another project's breakdown.
export function pickVisibleSession(groups: readonly DayGroup[], selected: string | null): Session | null {
  if (selected !== null) {
    for (const group of groups) {
      const match = group.sessions.find((session) => keyOf(session) === selected);
      if (match) return match;
    }
  }
  return groups[0]?.sessions[0] ?? null;
}

export function sessionActivity(s: Session): string {
  if (!s.counted) return 'Only agent activity observed';
  if (s.withAgent) return 'Human and agent activity overlapped';
  if (s.alone) return 'You and separate agent activity';
  return 'Your activity';
}

export function counts(sessions: Session[]): Record<Filter, number> {
  const out: Record<Filter, number> = { all: sessions.length, agent: 0, you: 0, alone: 0 };
  for (const s of sessions) out[kind(s)] += 1;
  return out;
}
