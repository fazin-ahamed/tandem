// SPDX-License-Identifier: AGPL-3.0-only
// The Sessions page: who was working in each session, and which of them a filter leaves lit.
import type { Session } from './timeline.ts';

export type Kind = 'agent' | 'you' | 'alone';
export type Filter = 'all' | Kind;

/** Who was working: your agent alongside you, just you, or the agent alone (not counted). */
export function kind(s: Session): Kind {
  if (!s.counted) return 'alone';
  return s.withAgent ? 'agent' : 'you';
}

/** The word under a session's time. */
export const kindWord = (s: Session) => (!s.counted ? 'not counted' : s.withAgent ? 'in tandem' : 'just you');

export const keyOf = (s: Session) => `${s.project}-${s.start}`;

export const isLit = (s: Session, filter: Filter, project: string) =>
  (filter === 'all' || kind(s) === filter) && (project === 'all' || s.project === project);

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
