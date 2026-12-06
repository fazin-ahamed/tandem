// SPDX-License-Identifier: AGPL-3.0-only
// The operator page's words. Nothing here decides access: the routes refuse anyone not named, and this module
// only puts an answer into a sentence, and says how fresh or how tired a number looks.

import type { Schemas } from './api/client.ts';
import { duration } from './format.ts';

export type Health = Schemas['Health'];
export type Coverage = Schemas['OpsCoverage'];
export type Research = Schemas['Research'];
export type Switch = Schemas['Switch'];
export type Lane = Schemas['Lane'];
export type Pointer = Schemas['Pointer'];
export type Candidate = Schemas['Candidate'];
export type Counterexample = Schemas['Counterexample'];

const MINUTE = 60_000;
/** Arrived in the last quarter hour is "just now". The worker runs every few minutes, so this is the honest band. */
const FRESH = 15 * MINUTE;
/** Past three hours, an ingest gap is a fault rather than a slow moment. */
const QUIET = 3 * 60 * MINUTE;

/** How long ago something landed, said so an operator can tell "busy" from "quiet" at a glance. */
export function freshness(iso: string | null | undefined, now = Date.now()): { label: string; tone: string } {
  if (!iso) return { label: 'nothing yet', tone: 'is-quiet' };
  const at = new Date(iso).getTime();
  if (Number.isNaN(at)) return { label: 'unknown', tone: 'is-quiet' };
  const age = Math.max(0, now - at);
  if (age <= FRESH) return { label: 'just now', tone: 'is-good' };
  if (age <= QUIET) return { label: `${Math.round(age / MINUTE)}m ago`, tone: 'is-warn' };
  return { label: `${Math.round(age / (60 * MINUTE))}h ago`, tone: 'is-bad' };
}

/** Used over ceiling, clamped: a day that spent more than it was allowed still shows as spent, not as 130%. */
export function percent(used: number, ceiling: number): number {
  if (!(ceiling > 0)) return 0;
  return Math.min(100, Math.max(0, Math.round((used / ceiling) * 100)));
}

/** The bar's own vocabulary: `.tone-N` colors a bar, while badges elsewhere read `.is-*`. */
export function barTone(pct: number): string {
  return pct >= 100 ? 'tone-3' : pct >= 75 ? 'tone-2' : 'tone-1';
}

/** "18m of 2h 0m". The ceiling is named with the used figure, so nobody reads a bare number as a budget. */
export function cpuLine(usedMs: number, ceilingMs: number): string {
  return `${duration(Math.floor(usedMs / 1000))} of ${duration(Math.floor(ceilingMs / 1000))}`;
}

export function caseLine(used: number, ceiling: number): string {
  return `${used} of ${ceiling} cases`;
}

const CANDIDATE: Record<string, { label: string; tone: string }> = {
  submitted: { label: 'Submitted', tone: 'is-quiet' },
  validated: { label: 'Validated', tone: 'is-quiet' },
  evaluating: { label: 'Evaluating', tone: 'is-warn' },
  shadow: { label: 'Shadow', tone: 'is-good' },
  promoted: { label: 'Promoted', tone: 'is-good' },
  rejected: { label: 'Rejected', tone: 'is-bad' },
  retired: { label: 'Retired', tone: 'is-bad' },
  cancelled: { label: 'Cancelled', tone: 'is-bad' },
};

const GATE: Record<string, { label: string; tone: string }> = {
  running: { label: 'Gate running', tone: 'is-warn' },
  passed: { label: 'Gate passed', tone: 'is-good' },
  failed: { label: 'Gate failed', tone: 'is-bad' },
  inconclusive: { label: 'Gate inconclusive', tone: 'is-warn' },
  cancelled: { label: 'Gate cancelled', tone: 'is-quiet' },
  invalid_dataset: { label: 'Dataset invalid', tone: 'is-bad' },
};

const COUNTEREXAMPLE: Record<string, { label: string; tone: string }> = {
  open: { label: 'Open', tone: 'is-warn' },
  reproduced: { label: 'Reproduced', tone: 'is-warn' },
  minimized: { label: 'Minimized', tone: 'is-warn' },
  candidate_proposed: { label: 'Fix proposed', tone: 'is-good' },
  fixed: { label: 'Fixed', tone: 'is-good' },
  not_a_bug: { label: 'Not a bug', tone: 'is-quiet' },
  expired: { label: 'Expired', tone: 'is-quiet' },
  promotion_blocked: { label: 'Blocks promotion', tone: 'is-bad' },
};

const CYCLE: Record<string, { label: string; tone: string }> = {
  queued: { label: 'Queued', tone: 'is-quiet' },
  running: { label: 'Running', tone: 'is-warn' },
  paused: { label: 'Paused', tone: 'is-bad' },
  completed: { label: 'Completed', tone: 'is-good' },
  failed: { label: 'Failed', tone: 'is-bad' },
  cancelled: { label: 'Cancelled', tone: 'is-quiet' },
};

const AVAILABILITY: Record<string, { label: string; tone: string }> = {
  available: { label: 'Available', tone: 'is-good' },
  degraded: { label: 'Degraded', tone: 'is-warn' },
  absent: { label: 'Absent', tone: 'is-bad' },
  unknown: { label: 'Unknown', tone: 'is-quiet' },
};

/** A closed vocabulary in, words out. An unknown value keeps its own name rather than being called healthy. */
export function word(list: Record<string, { label: string; tone: string }>, value: string) {
  return list[value] ?? { label: value, tone: 'is-quiet' };
}

export const candidateBadge = (state: string) => word(CANDIDATE, state);
export const gateBadge = (state: string) => word(GATE, state);
export const counterexampleBadge = (status: string) => word(COUNTEREXAMPLE, status);
export const cycleBadge = (state: string) => word(CYCLE, state);
export const availabilityBadge = (availability: string) => word(AVAILABILITY, availability);

/** The estimator an operator is running: the name, the version, and what it was promoted over. */
export function pointerLine(pointer: Pointer): string {
  const parts = [pointer.estimator_version, `revision ${pointer.revision}`, `since ${pointer.promoted_at.slice(0, 10)}`];
  if (pointer.previous_artifact_digest) parts.push('promoted over an earlier artifact');
  return parts.join(' · ');
}

/** The shadow lane, as a coverage figure only: how many revisions, over how many accounts, and when. */
export function laneLine(lane: Lane): string {
  const covered = lane.covered_accounts === 1 ? '1 account' : `${lane.covered_accounts} accounts`;
  const grades = Object.entries(lane.statuses)
    .map(([state, n]) => `${n} ${state}`)
    .join(', ');
  return `${lane.policy_id} · ${lane.revisions} revisions · ${covered}${grades ? ` · graded ${grades}` : ''}`;
}

/** What a held research queue is held by, said without implying the operator caused the automatic one. */
export function holdLine(switch_: Switch): string {
  if (switch_.operator_hold) return 'You paused research. It stays paused across a restart until resumed here.';
  if (switch_.paused) return `Research is held by its own guards: ${switch_.automatic_hold ?? 'a gauge crossed its line'}.`;
  return 'Research dispatches on its own. Nothing is holding it.';
}

/** The candidate's one-line summary: what it claims to be, and what the run said it is. */
export function candidateLine(candidate: Candidate): string {
  const derived = candidate.derived_class && candidate.derived_class !== candidate.declared_class
    ? ` (run says ${candidate.derived_class})`
    : '';
  const gate = candidate.gate ? `, ${gateBadge(candidate.gate.state).label.toLowerCase()}` : ', no gate run yet';
  return `${candidate.declared_class}${derived} · generated by ${candidate.generated_by}${gate}`;
}

/** Days of CPU left at today's rate, or "the day's share is spent". A day with no spend says so plainly. */
export function dayLine(cpuMs: number, ceilingMs: number): string {
  if (cpuMs <= 0) return 'Nothing spent today';
  const left = Math.max(0, ceilingMs - cpuMs);
  return `${duration(Math.floor(left / 1000))} of today’s share left`;
}
